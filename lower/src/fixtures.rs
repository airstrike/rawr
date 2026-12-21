//! What the lowering's tests and the package tier's tests of the lowering
//! share: the host types and facades they register, and the programs they
//! lower.

#[cfg(feature = "rust-import")]
use rawr_runtime::host::{facade, item, signature, type_ref};
use rawr_runtime::Engine;
#[cfg(feature = "rust-import")]
use rawr_runtime::{host, receiver, Shared};

#[cfg(feature = "rust-import")]
pub use super::exact::{forget_kept_cells, kept_cell_paths, mark_kept_cells};
#[cfg(feature = "rust-import")]
pub use super::wave::alone;

#[derive(Clone)]
pub struct RequiredValue;

#[cfg(feature = "rust-import")]
pub fn symbolic_imported(
    engine: &Engine,
    program: rawr_resolve::Program,
) -> Result<Box<[super::ImportedUse]>, rawr_resolve::ImportedFailure> {
    let host = engine.host_registry().share();
    let mut allocation = host::TestImportAllocation::default();
    let revealed = super::Revealed::new(engine, program, &host, &mut allocation, None)?;
    super::imported(engine, &revealed, &mut allocation, None, &|_| false).map(|output| output.uses)
}

/// Run `compile` with each compile's models built again at each round
/// and pass of its reveal, and again for its lowering, as before a
/// compile built them once (#2698): what a compile that extends its
/// models is compared with.
#[cfg(feature = "rust-import")]
pub fn rebuilt<T>(compile: impl FnOnce() -> T) -> T {
    super::models::rebuilt(compile)
}

/// Run `compile` with each extension of a compile's models compared with
/// models built again from the program it extended to, which panics where
/// they differ, and give how many extensions read the program again
/// instead (#2698).
#[cfg(feature = "rust-import")]
pub fn checked<T>(compile: impl FnOnce() -> T) -> (T, usize) {
    super::models::checked(compile)
}

#[cfg(feature = "rust-import")]
pub fn imported_program(engine: &Engine, source: &str) -> rawr_resolve::Program {
    rawr_resolve::resolve(
        engine.parse_unit(source).expect("imported fixture parses"),
        engine.host_registry(),
    )
    .expect("imported fixture headers resolve")
}

#[cfg(feature = "rust-import")]
pub fn imported_facade() -> facade::Definition {
    let mut builder = facade::Builder::new("imported", facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    let pair_identity = host::type_def::import::Identity::new([0x31; 32]);
    let copy_identity = host::type_def::import::Identity::new([0x33; 32]);
    let state_identity = host::type_def::import::Identity::new([0x35; 32]);
    builder.module("domain").unwrap();
    let pair_shape: Shared<host::type_def::Shape> = host::type_def::Shape::Struct {
        form: host::type_def::Form::Record,
        constructor: Some(rawr_identity::Selector::Unavailable),
        fields: Box::from([
            host::type_def::Field::new(
                "left".into(),
                type_ref::Type::builtin(type_ref::Builtin::I64),
                rawr_identity::Selector::Unavailable,
            ),
            host::type_def::Field::new(
                "flag".into(),
                type_ref::Type::builtin(type_ref::Builtin::Bool),
                rawr_identity::Selector::Unavailable,
            ),
        ]),
        constructible: true,
        unsupported: None,
        layout: None,
        places: Default::default(),
    }
    .into();
    builder
        .imported_type(
            "Pair",
            pair_identity,
            &[],
            Box::default(),
            Box::default(),
            pair_shape,
            &mut allocation,
        )
        .unwrap();
    builder
        .imported_type(
            "domain::State",
            state_identity,
            &[],
            Box::default(),
            Box::default(),
            host::type_def::Shape::Struct {
                form: host::type_def::Form::Record,
                constructor: None,
                fields: Box::from([
                    host::type_def::Field::new(
                        "dial".into(),
                        type_ref::Type::builtin(type_ref::Builtin::I64),
                        rawr_identity::Selector::Unavailable,
                    ),
                    host::type_def::Field::new(
                        "enabled".into(),
                        type_ref::Type::builtin(type_ref::Builtin::Bool),
                        rawr_identity::Selector::Unavailable,
                    ),
                ]),
                constructible: false,
                unsupported: None,
                layout: None,
                places: Default::default(),
            }
            .into(),
            &mut allocation,
        )
        .unwrap();
    let mut state_new = signature::Builder::new();
    state_new
        .parameter(type_ref::Type::builtin(type_ref::Builtin::I64))
        .parameter(type_ref::Type::builtin(type_ref::Builtin::Bool))
        .output(type_ref::Type::imported(state_identity, []));
    builder
        .item(
            item::Definition::associated_function("domain::State::new", state_new.finish())
                .unwrap()
                .imported(rawr_identity::Selector::Unavailable),
        )
        .unwrap();
    // A struct its crate keeps a field of private, and one rawr holds no
    // type for (D1193.1): a program that names either gets rustc's E0616.
    let guarded_identity = host::type_def::import::Identity::new([0x36; 32]);
    builder
        .imported_type(
            "domain::Guarded",
            guarded_identity,
            &[],
            Box::default(),
            Box::default(),
            host::type_def::Shape::Struct {
                form: host::type_def::Form::Record,
                constructor: None,
                fields: Box::from([
                    host::type_def::Field::new(
                        "open".into(),
                        type_ref::Type::builtin(type_ref::Builtin::I64),
                        rawr_identity::Selector::Unavailable,
                    ),
                    host::type_def::Field::new(
                        "secret".into(),
                        type_ref::Type::builtin(type_ref::Builtin::I64),
                        rawr_identity::Selector::Unavailable,
                    )
                    .with_place(
                        host::type_def::FieldVisibility::Private,
                        host::type_def::Family::Fixed,
                    ),
                ]),
                constructible: false,
                unsupported: None,
                layout: None,
                places: host::type_def::Places {
                    withheld: Box::from(["hidden".into()]),
                    borrowing: false,
                },
            }
            .into(),
            &mut allocation,
        )
        .unwrap();
    let mut guarded_new = signature::Builder::new();
    guarded_new.output(type_ref::Type::imported(guarded_identity, []));
    builder
        .item(
            item::Definition::associated_function("domain::Guarded::new", guarded_new.finish())
                .unwrap()
                .imported(rawr_identity::Selector::Unavailable),
        )
        .unwrap();
    builder
        .imported_type(
            "Holder",
            host::type_def::import::Identity::new([0x34; 32]),
            &[],
            Box::default(),
            Box::default(),
            host::type_def::Shape::Struct {
                form: host::type_def::Form::Record,
                constructor: Some(rawr_identity::Selector::Unavailable),
                fields: Box::from([host::type_def::Field::new(
                    "pair".into(),
                    type_ref::Type::imported(pair_identity, []),
                    rawr_identity::Selector::Unavailable,
                )]),
                constructible: true,
                unsupported: None,
                layout: None,
                places: Default::default(),
            }
            .into(),
            &mut allocation,
        )
        .unwrap();
    builder
        .imported_type(
            "CopyPair",
            copy_identity,
            &[
                rawr_runtime::capability::Kind::Copy,
                rawr_runtime::capability::Kind::Debug,
                rawr_runtime::capability::Kind::Clone,
            ],
            Box::default(),
            Box::default(),
            host::type_def::Shape::Struct {
                form: host::type_def::Form::Record,
                constructor: Some(rawr_identity::Selector::Unavailable),
                fields: Box::from([host::type_def::Field::new(
                    "value".into(),
                    type_ref::Type::builtin(type_ref::Builtin::I64),
                    rawr_identity::Selector::Unavailable,
                )]),
                constructible: true,
                unsupported: None,
                layout: None,
                places: Default::default(),
            }
            .into(),
            &mut allocation,
        )
        .unwrap();
    builder
        .imported_type(
            "Choice",
            host::type_def::import::Identity::new([0x32; 32]),
            &[rawr_runtime::capability::Kind::Clone],
            Box::default(),
            Box::default(),
            host::type_def::Shape::Enum {
                variants: Box::from([
                    host::type_def::Variant::new(
                        "Empty".into(),
                        Box::default(),
                        true,
                        rawr_identity::Selector::EnumVariant {
                            index: 0,
                            name: "Empty".into(),
                            form: rawr_identity::Form::Unit,
                        },
                    ),
                    host::type_def::Variant::new(
                        "Count".into(),
                        Box::from([host::type_def::Field::new(
                            "0".into(),
                            type_ref::Type::builtin(type_ref::Builtin::I64),
                            rawr_identity::Selector::Unavailable,
                        )]),
                        true,
                        rawr_identity::Selector::EnumVariant {
                            index: 1,
                            name: "Count".into(),
                            form: rawr_identity::Form::Tuple { arity: 1 },
                        },
                    ),
                ]),
                non_exhaustive: false,
            }
            .into(),
            &mut allocation,
        )
        .unwrap();
    for (name, mode) in [
        ("shared", receiver::Mode::Shared),
        ("mutable", receiver::Mode::Mutable),
        ("owned", receiver::Mode::Owned),
    ] {
        let mut signature = signature::Builder::new();
        signature.output(type_ref::Type::imported(pair_identity, []));
        builder
            .item(
                item::Definition::method(format!("Pair::{name}"), mode, signature.finish())
                    .unwrap()
                    .imported(rawr_identity::Selector::Unavailable),
            )
            .unwrap();
    }
    let mut combine = signature::Builder::new();
    combine
        .parameter(type_ref::Type::imported(pair_identity, []))
        .output(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(
            item::Definition::method("Pair::combine", receiver::Mode::Shared, combine.finish())
                .unwrap()
                .imported(rawr_identity::Selector::Unavailable),
        )
        .unwrap();
    let mut take_pair = signature::Builder::new();
    take_pair
        .parameter(type_ref::Type::imported(pair_identity, []))
        .output(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(
            item::Definition::function("take_pair", take_pair.finish())
                .unwrap()
                .imported(rawr_identity::Selector::Unavailable),
        )
        .unwrap();
    let mut take_copy = signature::Builder::new();
    take_copy
        .parameter(type_ref::Type::imported(copy_identity, []))
        .output(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(
            item::Definition::function("take_copy", take_copy.finish())
                .unwrap()
                .imported(rawr_identity::Selector::Unavailable),
        )
        .unwrap();
    let mut owned_copy = signature::Builder::new();
    owned_copy.output(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(
            item::Definition::method(
                "CopyPair::owned_copy",
                receiver::Mode::Owned,
                owned_copy.finish(),
            )
            .unwrap()
            .imported(rawr_identity::Selector::Unavailable),
        )
        .unwrap();
    builder.finish().unwrap()
}

#[cfg(feature = "rust-import")]
pub fn selector(id: u8) -> rawr_identity::Selector {
    rawr_identity::Selector::Function {
        item: rawr_identity::Definition::authenticated([id; 32]),
    }
}

pub fn program(engine: &Engine, source: &str) -> rawr_resolve::Program {
    rawr_resolve::resolve(engine.parse_unit(source).unwrap(), engine.host_registry()).unwrap()
}

/// What `engine`'s reveal of `program`, lent `kept`, finds: the instances
/// and the items and methods it gives the program, written out.
#[cfg(feature = "rust-import")]
pub fn revealed(
    engine: &Engine,
    program: rawr_resolve::Program,
    allocation: &mut impl host::ImportAllocation,
    kept: Option<&mut super::Lowerings>,
) -> String {
    let host = engine.host_registry().share();
    let revealed = super::Revealed::new(engine, program, &host, allocation, kept)
        .unwrap_or_else(|_| panic!("the fixture reveals"));
    format!(
        "{:?}\n{:?}\n{:?}",
        revealed.instances(),
        revealed.program().items(),
        revealed.program().methods()
    )
}

/// The interface a compile of `program` lent `kept` finishes, once its
/// reveal's rounds are done, from what they kept (`interface::Base`), and
/// the one built fresh of the program they revealed, each written out:
/// equal, as a round that adds instances keeps what the base read (#2698).
#[cfg(feature = "rust-import")]
pub fn interfaces(
    engine: &Engine,
    program: rawr_resolve::Program,
    allocation: &mut impl host::ImportAllocation,
    kept: &mut super::Lowerings,
) -> (String, String) {
    let host = engine.host_registry().share();
    let revealed = super::Revealed::new(engine, program, &host, allocation, Some(kept.lend(None)))
        .unwrap_or_else(|_| panic!("the fixture reveals"));
    let (program, models) = (revealed.program(), revealed.models());
    let reused = super::kept::interface(engine, kept, program, models);
    let fresh = super::interface::Interface::new(
        engine,
        program,
        models,
        &mut super::interface::Remembered::new(),
        None,
        &super::interface::Native::new(program, &models.host),
        None,
    );
    (format!("{reused:?}"), format!("{fresh:?}"))
}

/// What a compiler's interfaces keep from one compile to the next
/// (`interface::Remembered`), which a test lends each program's interface
/// (#2698).
#[cfg(feature = "rust-import")]
pub struct Interfaces(super::interface::Remembered);

#[cfg(feature = "rust-import")]
impl Default for Interfaces {
    /// Nothing kept yet.
    fn default() -> Self {
        Self(super::interface::Remembered::new())
    }
}

#[cfg(feature = "rust-import")]
impl Interfaces {
    /// The interface of `program` built from what the earlier ones kept,
    /// and the one built afresh, each written out with each walk's lookups
    /// (`Interface::listed`), with the identities of the sources whose
    /// walks the first walked again.
    pub fn interface(
        &mut self,
        engine: &Engine,
        program: &rawr_resolve::Program,
    ) -> (String, String, Vec<String>) {
        let models = |program: &rawr_resolve::Program| {
            let runtime =
                rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), program);
            super::models::Models::new(
                program,
                &Default::default(),
                runtime,
                engine.host_registry().share(),
                engine,
            )
        };
        let interface = |models: &super::models::Models, remembered| {
            super::interface::Interface::new(
                engine,
                program,
                models,
                remembered,
                None,
                &super::interface::Native::new(program, &models.host),
                None,
            )
        };
        let kept = interface(&models(program), &mut self.0);
        let fresh = interface(&models(program), &mut super::interface::Remembered::new());
        let rewalked = self.0.rewalked().iter().map(ToString::to_string).collect();
        let written = |interface: &Option<super::interface::Interface>| {
            let listed = interface.as_ref().map(super::interface::Interface::listed);
            format!("{interface:?}\n{listed:?}")
        };
        (written(&kept), written(&fresh), rewalked)
    }

    /// The identities of the sources whose earlier reads the last
    /// interface kept, as their resolution stamps and texts held.
    pub fn kept(&self) -> Vec<String> {
        self.0.kept().iter().map(ToString::to_string).collect()
    }

    /// How many walks the last interface grew, and how many sets of new
    /// declarations it walked the closure of for them, once per set
    /// whatever the number of walks that see it.
    pub fn grown(&self) -> (usize, usize) {
        self.0.grown()
    }

    /// How many walks the last interface's sums read whole, rather than
    /// from what the one before read of them.
    pub fn summed(&self) -> usize {
        self.0.summed()
    }
}

/// An interface's base of a program, kept to be extended to the program a
/// piece grows it to (`interface::Base::extend`, #2698).
#[cfg(feature = "rust-import")]
pub struct Bases {
    base: super::interface::Base,
    remembered: super::interface::Remembered,
}

#[cfg(feature = "rust-import")]
impl Bases {
    /// The base of `program`'s interface.
    pub fn new(engine: &Engine, program: &rawr_resolve::Program) -> Self {
        let mut remembered = super::interface::Remembered::new();
        let models = Self::models(engine, program);
        let native = super::interface::Native::new(program, &models.host);
        let base = super::interface::Base::new(
            engine,
            program,
            &models,
            &mut remembered,
            None,
            &native,
            None,
        )
        .expect("the base is written");
        Self { base, remembered }
    }

    /// Where the base extended to `program`, which a piece grew, differs
    /// from the base built afresh of it, and where the base before it does,
    /// each the first part that differs: `None` where none does.
    pub fn extended(
        &mut self,
        engine: &Engine,
        program: &rawr_resolve::Program,
    ) -> (Option<String>, Option<String>) {
        let models = Self::models(engine, program);
        let native = super::interface::Native::new(program, &models.host);
        let mut anew = super::interface::Remembered::new();
        let fresh =
            super::interface::Base::new(engine, program, &models, &mut anew, None, &native, None)
                .expect("the base is written");
        let before = self
            .remembered
            .differs(&self.base, (&fresh, &anew), (program, &models));
        let extended = self
            .base
            .extend(
                engine,
                (program, &models),
                (&mut self.remembered, None),
                (&native, None),
            )
            .expect("the extended base is written");
        assert!(
            self.remembered.joined(),
            "a piece adds to the declarations that were"
        );
        let differs = self
            .remembered
            .differs(&extended, (&fresh, &anew), (program, &models));
        self.base = extended;
        (differs, before)
    }

    fn models(engine: &Engine, program: &rawr_resolve::Program) -> super::models::Models {
        let runtime =
            rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), program);
        super::models::Models::new(
            program,
            &Default::default(),
            runtime,
            engine.host_registry().share(),
            engine,
        )
    }
}

/// The instances `engine`'s reveal of `program`, lent `kept`, has, each
/// instance's name by its template's and its types' names.
#[cfg(feature = "rust-import")]
pub fn instances(
    engine: &Engine,
    program: rawr_resolve::Program,
    allocation: &mut impl host::ImportAllocation,
    kept: Option<&mut super::Lowerings>,
) -> std::collections::BTreeMap<(String, Vec<String>), String> {
    let host = engine.host_registry().share();
    let revealed = super::Revealed::new(engine, program, &host, allocation, kept)
        .unwrap_or_else(|_| panic!("the fixture reveals"));
    revealed
        .instances()
        .templates
        .iter()
        .flat_map(|(template, listed)| {
            listed.iter().map(move |(names, key)| {
                (
                    (
                        template.name().to_string(),
                        names.iter().map(ToString::to_string).collect(),
                    ),
                    key.name().to_string(),
                )
            })
        })
        .collect()
}

/// What the lowering of `program`'s source whose path ends with `file`
/// and its bodies' reveal read.
#[cfg(feature = "rust-import")]
pub fn reads(engine: &Engine, program: &rawr_resolve::Program, file: &str) -> ([u8; 32], [u8; 32]) {
    let runtime = rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), program);
    let models = super::models::Models::new(
        program,
        &Default::default(),
        runtime,
        engine.host_registry().share(),
        engine,
    );
    let native = super::interface::Native::new(program, &models.host);
    let interface = super::interface::Interface::new(
        engine,
        program,
        &models,
        &mut super::interface::Remembered::new(),
        None,
        &native,
        None,
    )
    .unwrap();
    let source = (0..program.source().texts().count())
        .map(rawr_runtime::program::source::Id::from_index)
        .find(|source| program.source().identity_at(*source).ends_with(file))
        .unwrap();
    (
        interface.of(source).key(b""),
        interface.revealed(source).key(b""),
    )
}

/// What `w`'s results read of a program whose modules `v` and `w` are held
/// as crate-source modules (`demand_reads`).
#[derive(Debug, PartialEq)]
pub struct Reads {
    /// A demand read of a template of `w` (`Interface::opened`).
    pub demand: [u8; 32],
    /// Its bodies' reveal (`Interface::revealed`).
    pub reveal: [u8; 32],
    /// Its lowering (`Interface::of`).
    pub lowering: [u8; 32],
    /// What a demand read reads of the program type `Message`
    /// (`Interface::types`).
    pub message: Option<[u8; 32]>,
}

/// What `w`'s results read of `program`, its modules `v` and `w` held as
/// crate-source modules.
#[cfg(feature = "rust-import")]
pub fn demand_reads(engine: &Engine, program: rawr_resolve::Program) -> Reads {
    let mut held = None;
    let program = program.renamed_scripts(|script| {
        let namespace = script.namespace();
        let [module] = namespace.modules() else {
            return None;
        };
        if module.as_str() == "w" {
            held = Some(script.source());
        }
        Some(rawr_resolve::Namespace::from_parts(
            namespace.package().clone(),
            Box::new([format!("__rawr_crate__{module}").into()]),
        ))
    });
    let held = held.unwrap();
    let runtime = rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
    let models = super::models::Models::new(
        &program,
        &Default::default(),
        runtime,
        engine.host_registry().share(),
        engine,
    );
    let native = super::interface::Native::new(&program, &models.host);
    let interface = super::interface::Interface::new(
        engine,
        &program,
        &models,
        &mut super::interface::Remembered::new(),
        None,
        &native,
        None,
    )
    .unwrap();
    Reads {
        demand: interface.opened(held).key(b""),
        reveal: interface.revealed(held).key(b""),
        lowering: interface.of(held).key(b""),
        message: interface.types("Message", super::interface::Through::Representation),
    }
}

/// What each source's kept results read of a program, by the source's
/// identity: its lowering's, its bodies' readings' and its templates'
/// demand reads' inputs, but for each body's own (`kept::part_inputs`,
/// `kept::reading_inputs`, `kept::demand_inputs`), and the lookups its
/// lowering's and its readings' names made (`interface::Lookup`).
#[cfg(feature = "rust-import")]
#[derive(Clone)]
pub struct Keys(std::collections::BTreeMap<String, Read>);

/// What one source's kept results read (`Keys`): their inputs, and the
/// lookups its lowering's and its readings' names made.
#[cfg(feature = "rust-import")]
type Read = ([super::parts::Parts; 3], [super::interface::Lookups; 2]);

#[cfg(feature = "rust-import")]
impl Keys {
    /// What each source of `program` reads of it.
    pub fn of(engine: &Engine, program: &rawr_resolve::Program) -> Self {
        let runtime =
            rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), program);
        let models = super::models::Models::new(
            program,
            &Default::default(),
            runtime,
            engine.host_registry().share(),
            engine,
        );
        let native = super::interface::Native::new(program, &models.host);
        let interface = super::interface::Interface::new(
            engine,
            program,
            &models,
            &mut super::interface::Remembered::new(),
            None,
            &native,
            None,
        )
        .unwrap();
        let spans = super::kept::body_spans(program);
        Self(
            (0..program.source().texts().count())
                .map(rawr_runtime::program::source::Id::from_index)
                .map(|source| {
                    let inputs = [
                        super::kept::part_inputs(
                            (program, &interface),
                            source,
                            &[],
                            rawr_runtime::OptimizationLevel::default(),
                            super::kept::Part::Bodies,
                        ),
                        super::kept::reading_inputs(
                            program,
                            source,
                            spans.get(&source).map_or(&[], Vec::as_slice),
                            &interface,
                        ),
                        super::kept::demand_inputs(program, source, &interface),
                    ];
                    (
                        program.source().identity_at(source).to_owned(),
                        (
                            inputs,
                            [
                                interface.reached(source),
                                interface
                                    .revealed_reached_at(super::interface::Site::Source(source)),
                            ],
                        ),
                    )
                })
                .collect(),
        )
    }

    /// What each function and method of `program`'s crate-source modules
    /// reads of it, by its source's identity and its key: its readings'
    /// and its demand reads' inputs and its lowering's, but for its body's
    /// own (`kept::item_inputs`, `Interface::site`), and the lookups its
    /// lowering's and its readings' names made.
    pub(super) fn items(
        program: &rawr_resolve::Program,
        interface: &super::interface::Interface,
    ) -> Self {
        use super::interface::Site;
        let functions = program
            .items()
            .iter()
            .filter_map(|shell| match &shell.kind {
                rawr_resolve::item::Kind::Function(function) => {
                    Some((shell.source, shell.key.as_ref()?, function.body.span))
                }
                _ => None,
            })
            .chain(
                program
                    .methods()
                    .iter()
                    .map(|definition| (definition.source(), definition.key(), definition.body())),
            );
        Self(
            functions
                .filter_map(|(source, key, body)| {
                    let site = interface.site(source, body);
                    let Site::Item(_) = site else {
                        return None;
                    };
                    let inputs = [
                        super::kept::item_inputs(program, source, site, interface),
                        interface.lowering_at(site),
                        interface.opened_at(site).clone(),
                    ];
                    Some((
                        format!("{}|{key:?}", program.source().identity_at(source)),
                        (
                            inputs,
                            [
                                interface.reached_at(site),
                                interface.revealed_reached_at(site),
                            ],
                        ),
                    ))
                })
                .collect(),
        )
    }

    /// The identity of each source or item it holds the reads of.
    pub fn read(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// Each source both read, by its identity, whose reads differ in
    /// `now`, with the first input of each family that differs.
    pub fn changed(&self, now: &Self) -> std::collections::BTreeMap<String, Vec<String>> {
        self.0
            .iter()
            .filter_map(|(identity, (before, looked))| {
                let (after, looks) = now.0.get(identity)?;
                let differ = before
                    .iter()
                    .zip(after)
                    .filter_map(|(before, after)| before.first_difference(after))
                    .map(|input| input.to_string())
                    .chain(
                        looked
                            .iter()
                            .zip(looks)
                            .filter_map(|(looked, looks)| looked.changed(looks)),
                    )
                    .collect::<Vec<_>>();
                (!differ.is_empty()).then(|| (identity.clone(), differ))
            })
            .collect()
    }
}

/// Whether a check of `program` that keeps what it found of each source
/// lets the next check reuse each, by the source's identity (`kept::
/// Checks`): the inline modules of one file are each their own.
#[cfg(feature = "rust-import")]
pub fn checks_kept(engine: &Engine, program: &rawr_resolve::Program) -> Vec<(String, bool)> {
    let runtime = rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), program);
    let models = super::models::Models::new(
        program,
        &Default::default(),
        runtime,
        engine.host_registry().share(),
        engine,
    );
    let sources = (0..program.source().texts().count())
        .map(rawr_runtime::program::source::Id::from_index)
        .collect::<Vec<_>>();
    let mut lowerings = super::Lowerings::new();
    let mut checks = super::kept::Checks::open(engine, &mut lowerings, program, &models).unwrap();
    let keys = sources
        .iter()
        .map(|source| checks.key(*source, program, std::iter::empty()))
        .collect::<Vec<_>>();
    for (source, key) in sources.iter().zip(&keys) {
        checks.keep(
            (program, *source),
            *key,
            Vec::new(),
            Default::default(),
            super::kept::Outside::new(Vec::new(), Vec::new()),
            None,
        );
    }
    drop(checks);
    let mut checks = super::kept::Checks::open(engine, &mut lowerings, program, &models).unwrap();
    for source in &sources {
        checks.key(*source, program, std::iter::empty());
    }
    sources
        .iter()
        .zip(keys)
        .map(|(source, key)| {
            let reused = checks.reuse((program, *source), key, &models).is_some();
            (
                super::naming::source_names(program)[source.index()].to_string(),
                reused,
            )
        })
        .collect()
}

/// What a reveal for each purpose gives of a program (#2698).
#[cfg(feature = "rust-import")]
#[derive(Debug)]
pub struct Purposes {
    /// The executable lowered from a reveal for the native build's plan,
    /// which reads ahead, and from one for the executable, which doesn't:
    /// each its text, then the uses it collects.
    pub executables: [String; 2],
    /// The native planner's input (`imported`), its uses then its
    /// prepared set: read fresh, then by a runner whose lowerings a save's
    /// reveal and lowering kept first.
    pub planned: [String; 2],
    /// The paths of the uses the planner's input prepares, read fresh.
    pub prepared: Vec<String>,
    /// The paths of what the executable's reveal read ahead
    /// (`Instances::ahead`).
    pub ahead: Vec<String>,
}

/// What a reveal for each purpose gives of the program `program` makes
/// (`Purposes`).
#[cfg(feature = "rust-import")]
pub fn purposes(engine: &Engine, program: impl Fn() -> rawr_resolve::Program) -> Purposes {
    let host = engine.host_registry().share();
    let executable = |purpose: super::Purpose, kept: Option<&mut super::Lowerings>| {
        let mut kept = kept.map(|kept| kept.lend(None));
        let mut allocation = host::TestImportAllocation::default();
        let revealed = match purpose {
            super::Purpose::Plan => super::Revealed::sourcing(
                engine,
                program(),
                &host,
                &mut allocation,
                kept.as_deref_mut(),
                None,
            ),
            super::Purpose::Executable => super::Revealed::executable(
                engine,
                program(),
                &host,
                &mut allocation,
                kept.as_deref_mut(),
                None,
            ),
        }
        .unwrap_or_else(|_| panic!("the fixture reveals"));
        let (output, imported) = super::with_uses(
            engine,
            kept,
            &revealed,
            &mut allocation,
            None,
            rawr_runtime::OptimizationLevel::None,
        )
        .unwrap_or_else(|_| panic!("the fixture lowers"));
        let ahead = revealed
            .instances()
            .ahead
            .iter()
            .map(|used| used.path.to_string())
            .collect::<Vec<_>>();
        (format!("{:?}\n{:?}", output.ast, imported.uses), ahead)
    };
    let (planned_executable, _) = executable(super::Purpose::Plan, None);
    let mut kept = super::Lowerings::new();
    let (saved_executable, ahead) = executable(super::Purpose::Executable, Some(&mut kept));
    let planned = |kept: Option<&mut super::Lowerings>| {
        let mut kept = kept.map(|kept| kept.lend(None));
        let mut allocation = host::TestImportAllocation::default();
        let revealed = super::Revealed::sourcing(
            engine,
            program(),
            &host,
            &mut allocation,
            kept.as_deref_mut(),
            None,
        )
        .unwrap_or_else(|_| panic!("the fixture reveals"));
        super::imported(engine, &revealed, &mut allocation, kept, &|_| false)
            .unwrap_or_else(|_| panic!("the fixture's uses are read"))
    };
    let fresh = planned(None);
    let after = planned(Some(&mut kept));
    let written =
        |output: &super::ImportedOutput| format!("{:?}\n{:?}", output.uses, output.prepared);
    Purposes {
        executables: [planned_executable, saved_executable],
        planned: [written(&fresh), written(&after)],
        prepared: fresh
            .prepared
            .iter()
            .map(|used| used.path.to_string())
            .collect(),
        ahead,
    }
}

/// Run `compile` with each executable's reveal reading ahead, as the
/// native build's plan's does (`Purpose::Plan`): what a test of a save
/// that skips that walk compares the save with (#2698).
#[cfg(feature = "rust-import")]
pub fn reading_ahead<T>(compile: impl FnOnce() -> T) -> T {
    super::imported::reading_ahead(compile)
}
