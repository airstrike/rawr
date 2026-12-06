//! The closed selector of an imported operation.

use serde::{Deserialize, Serialize};

use crate::ownership;
use crate::{Allocation, Definition, Field, Form, Framed};

/// Closed semantic selector for every symbolic imported operation.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Selector {
    /// The type's own declaration.
    Declaration,
    /// A struct's constructor.
    StructConstructor(Form),
    /// A struct's field.
    StructField(Field),
    /// An enum's variant, at its position in the enum's declaration.
    EnumVariant {
        /// Its position in the enum.
        index: u32,
        /// Its name.
        name: Box<str>,
        /// Its constructor's grammar.
        form: Form,
    },
    /// A free function.
    Function {
        /// The function's definition.
        item: Definition,
    },
    /// A free constant.
    Constant {
        /// The constant's definition.
        item: Definition,
    },
    /// A method, called with the receiver it takes.
    Method {
        /// The method's definition.
        item: Definition,
        /// How it takes its receiver.
        receiver: ownership::Receiver,
    },
    /// An associated function without a receiver.
    AssociatedFunction {
        /// The function's definition.
        item: Definition,
    },
    /// An associated constant.
    AssociatedConstant {
        /// The constant's definition.
        item: Definition,
    },
    /// An operation no import can bind.
    Unavailable,
}

impl Selector {
    /// Return the stable canonical selector digest used by host proof fingerprints.
    #[must_use]
    pub fn fingerprint(&self) -> [u8; 32] {
        let mut framed = Framed::new(b"rawr.identity.selector/v1");
        framed.selector(self);
        framed.finish()
    }

    /// Return checked dynamic ownership retained by a selector clone.
    #[must_use]
    pub fn retained_bytes(&self) -> Option<usize> {
        match self {
            Self::StructConstructor(form) => form_bytes(form),
            Self::StructField(field) => Some(field.name().len()),
            Self::EnumVariant { name, form, .. } => name.len().checked_add(form_bytes(form)?),
            Self::Declaration
            | Self::Function { .. }
            | Self::Constant { .. }
            | Self::Method { .. }
            | Self::AssociatedFunction { .. }
            | Self::AssociatedConstant { .. }
            | Self::Unavailable => Some(0),
        }
    }

    /// Fallibly duplicate this selector after its retained size is charged.
    ///
    /// # Errors
    ///
    /// Returns [`Allocation`] when a name or a field list can't be reserved.
    pub fn try_clone(&self) -> Result<Self, Allocation> {
        fn field(field: &Field) -> Result<Field, Allocation> {
            let mut name = String::new();
            name.try_reserve_exact(field.name().len())
                .map_err(|_| Allocation)?;
            name.push_str(field.name());
            Ok(Field::new(field.index(), name.into_boxed_str()))
        }

        fn form(form: &Form) -> Result<Form, Allocation> {
            Ok(match form {
                Form::Unit => Form::Unit,
                Form::Tuple { arity } => Form::Tuple { arity: *arity },
                Form::Named { fields } => {
                    let mut cloned = Vec::new();
                    cloned
                        .try_reserve_exact(fields.len())
                        .map_err(|_| Allocation)?;
                    for source in fields {
                        cloned.push(field(source)?);
                    }
                    Form::Named {
                        fields: cloned.into_boxed_slice(),
                    }
                }
            })
        }

        Ok(match self {
            Self::Declaration => Self::Declaration,
            Self::StructConstructor(source) => Self::StructConstructor(form(source)?),
            Self::StructField(source) => Self::StructField(field(source)?),
            Self::EnumVariant {
                index,
                name,
                form: source,
            } => {
                let mut cloned = String::new();
                cloned
                    .try_reserve_exact(name.len())
                    .map_err(|_| Allocation)?;
                cloned.push_str(name);
                Self::EnumVariant {
                    index: *index,
                    name: cloned.into_boxed_str(),
                    form: form(source)?,
                }
            }
            Self::Function { item } => Self::Function { item: *item },
            Self::Constant { item } => Self::Constant { item: *item },
            Self::Method { item, receiver } => Self::Method {
                item: *item,
                receiver: *receiver,
            },
            Self::AssociatedFunction { item } => Self::AssociatedFunction { item: *item },
            Self::AssociatedConstant { item } => Self::AssociatedConstant { item: *item },
            Self::Unavailable => Self::Unavailable,
        })
    }
}

impl std::hash::Hash for Selector {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&self.fingerprint(), state);
    }
}

fn form_bytes(form: &Form) -> Option<usize> {
    match form {
        Form::Named { fields } => fields.iter().try_fold(0_usize, |bytes, field| {
            bytes
                .checked_add(std::mem::size_of::<Field>())?
                .checked_add(field.name().len())
        }),
        Form::Unit | Form::Tuple { .. } => Some(0),
    }
}
