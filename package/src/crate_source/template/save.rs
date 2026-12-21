//! What a compile reads of its crates' template rows (D1188.1): a piece's
//! closure from its rows' fragments (`interpreted::Boundary::piece`), and
//! an appended function's erased read from its row's facts, evaluated
//! against the compile's build (`rawr_lower::Sourcing::erased`). A row it
//! lacks fills on that miss; a fact it can't decide leaves the work to the
//! path that runs without rows.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use super::erased::{Build, Declared, Held};
use super::{Place, SiblingKind, Target, Templates};
use crate::crate_source::fetch::{Configuration, Fetched};
use crate::crate_source::index::scope::ModuleId;
use rawr_runtime::ImmutableString;

/// A compile's reads of its crates' rows.
#[derive(Default)]
pub(crate) struct Save {
    /// The cells, opened at the first read.
    templates: RefCell<Option<Templates>>,
    /// Each function a piece declares, by its program module's name and
    /// its own, with its canonical identity and its package.
    pieced: RefCell<BTreeMap<(ImmutableString, String), (Target, usize)>>,
    /// Under `RAWR_TEMPLATES_AUDIT=1`, each read the facts gave, by its
    /// key, which decides nothing: the parser's read is set beside it.
    audited: RefCell<BTreeMap<String, Option<rawr_lower::Erased>>>,
}

/// The rows the compile filled join their cells' files once it is done
/// with them.
impl Drop for Save {
    fn drop(&mut self) {
        if let Some(templates) = self.templates.take() {
            templates.unwritten().write_in_background();
        }
    }
}

/// Whether this process audits the facts against the parser's reads.
pub(crate) fn audits() -> bool {
    std::env::var_os("RAWR_TEMPLATES_AUDIT").is_some_and(|audit| audit == "1")
}

/// A piece's closure (`interpreted::Closure`): the functions of its
/// module it declares and the types of its module it names that it must
/// hold.
pub(crate) struct Closed {
    pub(crate) functions: BTreeSet<String>,
    pub(crate) types: Vec<String>,
}

impl Save {
    /// The closure of the function `item`, following each sibling `needs`
    /// says the piece must hold, from its module's rows. None when a row
    /// can't be read.
    pub(crate) fn closure(
        &self,
        configuration: &Configuration,
        manifest: &std::path::Path,
        item: &Fetched,
        needs: impl Fn(&str, SiblingKind) -> bool,
    ) -> Option<Closed> {
        let crates = configuration.crates();
        let package = item.module.package;
        // An inline module's items share its parent's file, whose items a
        // fragment's siblings are: its closure is the file's to read.
        let index = crates.package(package);
        let module = index.modules.get(item.module.module)?;
        if module
            .parent
            .is_some_and(|parent| index.modules[parent].file == module.file)
        {
            return None;
        }
        let mut templates = self.templates.borrow_mut();
        let templates = templates.get_or_insert_with(|| open(configuration, manifest));
        let place = |name: &str| Place {
            module: item.canonical.module.clone(),
            name: name.to_owned(),
        };
        let mut functions = BTreeSet::from([item.canonical.name.clone()]);
        let mut types = Vec::new();
        let mut pending = vec![item.canonical.name.clone()];
        while let Some(name) = pending.pop() {
            let row = templates.row(crates, package, &place(&name))?;
            for sibling in &row.fragment.siblings {
                if functions.contains(&sibling.name) || types.contains(&sibling.name) {
                    continue;
                }
                if !needs(&sibling.name, sibling.kind) {
                    continue;
                }
                match sibling.kind {
                    SiblingKind::Function => {
                        functions.insert(sibling.name.clone());
                        pending.push(sibling.name.clone());
                    }
                    SiblingKind::Type => types.push(sibling.name.clone()),
                    // A static's declaration is the piece's, with no row.
                    SiblingKind::Static => {
                        functions.insert(sibling.name.clone());
                    }
                }
            }
        }
        types.sort();
        Some(Closed { functions, types })
    }

    /// What `roots`' crate code calls by its rows' typed edges, each by the
    /// need a round would find for it where `runs` keeps it (D1188.2,
    /// [`super::batch::walk`]), against the build `registry` holds.
    pub(crate) fn batch(
        &self,
        (configuration, manifest): (&Configuration, &std::path::Path),
        registry: &rawr_runtime::host::Registry,
        roots: Vec<super::batch::Reached>,
        runs: &mut dyn FnMut(&rawr_lower::Need) -> bool,
    ) -> Vec<rawr_lower::Need> {
        let mut templates = self.templates.borrow_mut();
        let templates = templates.get_or_insert_with(|| open(configuration, manifest));
        super::batch::walk(templates, configuration, registry, roots, runs)
    }

    /// Keeps `erased`, the facts' read of `key`, for the parser's to be set
    /// beside it ([`Self::compare`]).
    pub(crate) fn audit(&self, key: &rawr_runtime::item::Key, erased: Option<rawr_lower::Erased>) {
        self.audited.borrow_mut().insert(key.to_string(), erased);
    }

    /// Says on stderr where the facts' read of `key` disagrees with the
    /// parser's, which found `reaches` (D1188's reversal condition).
    pub(crate) fn compare(&self, key: &rawr_runtime::item::Key, reaches: bool) {
        let audited = self.audited.borrow();
        let Some(derived) = audited.get(&key.to_string()) else {
            return;
        };
        match derived {
            Some(derived) if derived.reaches == reaches && derived.siblings.is_empty() => {}
            Some(derived) => eprintln!(
                "rawr: template facts read `{key}` as {derived:?}, the parser as reaching {reaches}"
            ),
            None => eprintln!(
                "rawr: template facts leave `{key}` undecided, the parser reads {reaches}"
            ),
        }
    }

    /// Notes that a piece of the program module `declaring` declares each
    /// of `functions`, functions of the module of `item`.
    pub(crate) fn pieced<'f>(
        &self,
        declaring: &ImmutableString,
        item: &Fetched,
        functions: impl IntoIterator<Item = &'f str>,
    ) {
        let mut pieced = self.pieced.borrow_mut();
        for function in functions {
            let target = Target {
                package: item.canonical.package.clone(),
                place: Place {
                    module: item.canonical.module.clone(),
                    name: function.to_owned(),
                },
            };
            pieced.insert(
                (declaring.clone(), function.to_owned()),
                (target, item.module.package),
            );
        }
    }

    /// What the erased read of the function `key`, which a piece declares,
    /// finds against the build `registry` holds, in `program`, from its
    /// row's facts.
    pub(crate) fn erased(
        &self,
        configuration: &Configuration,
        manifest: &std::path::Path,
        (registry, program): (&rawr_runtime::host::Registry, &rawr_resolve::Program),
        key: &rawr_runtime::item::Key,
    ) -> Option<rawr_lower::Erased> {
        let [module] = key.modules() else {
            return None;
        };
        let (target, package) = self
            .pieced
            .borrow()
            .get(&(module.clone(), key.name().to_owned()))
            .cloned()?;
        let mut templates = self.templates.borrow_mut();
        let templates = templates.get_or_insert_with(|| open(configuration, manifest));
        let facts = templates
            .row(configuration.crates(), package, &target.place)?
            .erased
            .clone()?;
        facts.read(
            &target,
            &Registered {
                configuration,
                registry,
                program,
            },
        )
    }
}

/// The cells of `configuration`'s crates, of the project at `manifest`.
fn open(configuration: &Configuration, manifest: &std::path::Path) -> Templates {
    let crates = configuration.crates();
    let linked = super::linked(crates, manifest);
    let directory = manifest.parent().unwrap_or(std::path::Path::new("."));
    Templates::new(linked, directory, &super::home())
}

/// A save's build: what `registry` holds, at the paths the program binds
/// `configuration`'s crate items at, and what `program` declares of them.
struct Registered<'b> {
    configuration: &'b Configuration,
    registry: &'b rawr_runtime::host::Registry,
    program: &'b rawr_resolve::Program,
}

impl Registered<'_> {
    /// The path the build binds the item `target` names at, by its
    /// program module (D1186.2).
    fn path(&self, target: &Target) -> Option<String> {
        Some(self.module(target)?.item(&target.place.name))
    }

    /// The program module of the crate module that declares `target`.
    fn module(&self, target: &Target) -> Option<crate::crate_source::fetch::ProgramModule> {
        let crates = self.configuration.crates();
        let package = crates.graph().index_of(&target.package)?;
        let module = crates
            .package(package)
            .modules
            .iter()
            .position(|module| module.path == target.place.module)?;
        self.configuration
            .program_module_of(ModuleId { package, module })
    }
}

impl Build for Registered<'_> {
    fn function(&self, function: &Target) -> Option<Held> {
        let path = self.path(function)?;
        Some(held(crate::crate_source::interpreted::holds_value(
            &path,
            self.registry,
        )))
    }

    fn declared(&self, function: &Target) -> Option<Declared> {
        let module = self.module(function)?.name();
        Some(
            if crate::crate_source::interpreted::declares_function(
                self.program,
                &module,
                &function.place.name,
            ) {
                Declared::Program
            } else {
                Declared::Nowhere
            },
        )
    }

    fn member(&self, owner: &Target, name: &str) -> Option<Held> {
        let path = format!("{}::{name}", self.path(owner)?);
        Some(held(crate::crate_source::interpreted::holds_value(
            &path,
            self.registry,
        )))
    }

    fn resident(&self, owner: &Target) -> Option<Held> {
        let path = self.path(owner)?;
        Some(held(crate::crate_source::interpreted::resident_type(
            &path,
            self.registry,
        )))
    }

    fn trait_(&self, owner: &Target) -> Option<Held> {
        let path = self.path(owner)?;
        Some(held(crate::crate_source::interpreted::held(
            &path,
            self.registry,
        )))
    }
}

/// Where a build that answers `native` for an item has it.
fn held(native: bool) -> Held {
    if native {
        Held::Native
    } else {
        Held::Source
    }
}
