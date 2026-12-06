//! This crate contains procedural macros to make creating Rawr plugin modules much easier.
//!
//! # Export an Entire Rust Module to a Rawr `Module`
//!
//! ```
//! use rawr::package::Compiler;
//! use rawr::{Engine, EvalAltResult, FLOAT};
//! use rawr::plugin::*;
//!
//! #[export_module]
//! mod advanced_math {
//!     pub fn euclidean_distance(x1: FLOAT, y1: FLOAT, x2: FLOAT, y2: FLOAT) -> FLOAT {
//!         ((y2 - y1).abs().powf(2.0) + (x2 -x1).abs().powf(2.0)).sqrt()
//!     }
//! }
//!
//! # fn main() -> Result<(), rawr::package::eval::Error> {
//! let mut engine = Engine::new();
//! engine.register_global_module(exported_module!(advanced_math).into());
//!
//! assert_eq!(Compiler::new(&engine).eval::<FLOAT>("euclidean_distance(0.0, 1.0, 0.0, 42.0)")?, 41.0);
//! #   Ok(())
//! # }
//! ```

use proc_macro::TokenStream;
use quote::quote;
use syn::{parse_macro_input, spanned::Spanned, DeriveInput, Path};

mod attrs;
mod custom_type;
mod export;
mod function;
mod module;
mod rawr_module;
mod register;

#[cfg(test)]
mod test;

/// Attribute, when put on a Rust module, turns it into a _plugin module_.
///
/// # Usage
///
/// ```
/// # use rawr::package::Compiler;
/// # use rawr::{Engine, Module, EvalAltResult};
/// use rawr::plugin::*;
///
/// #[export_module]
/// mod my_plugin_module {
///     pub fn foo(x: i64) -> i64 { x * 2 }
///     pub fn bar() -> i64 { 21 }
/// }
///
/// # fn main() -> Result<(), rawr::package::eval::Error> {
/// let mut engine = Engine::new();
///
/// let module = exported_module!(my_plugin_module);
///
/// engine.register_global_module(module.into());
///
/// assert_eq!(Compiler::new(&engine).eval::<i64>("foo(bar())")?, 42);
/// # Ok(())
/// # }
/// ```
#[proc_macro_attribute]
pub fn export_module(args: TokenStream, input: TokenStream) -> TokenStream {
    let parsed_params = match crate::attrs::outer_item_attributes(args.into(), "export_module") {
        Ok(args) => args,
        Err(err) => return err.to_compile_error().into(),
    };
    let mut module_def = parse_macro_input!(input as module::Module);
    if let Err(e) = module_def.set_params(parsed_params) {
        return e.to_compile_error().into();
    }

    let tokens = module_def.generate();
    TokenStream::from(tokens)
}

/// Macro to generate a Rawr `Module` from a _plugin module_ defined via [`#[export_module]`][macro@export_module].
///
/// # Usage
///
/// ```
/// # use rawr::package::Compiler;
/// # use rawr::{Engine, Module, EvalAltResult};
/// use rawr::plugin::*;
///
/// #[export_module]
/// mod my_plugin_module {
///     pub fn foo(x: i64) -> i64 { x * 2 }
///     pub fn bar() -> i64 { 21 }
/// }
///
/// # fn main() -> Result<(), rawr::package::eval::Error> {
/// let mut engine = Engine::new();
///
/// let module = exported_module!(my_plugin_module);
///
/// engine.register_global_module(module.into());
///
/// assert_eq!(Compiler::new(&engine).eval::<i64>("foo(bar())")?, 42);
/// # Ok(())
/// # }
/// ```
#[proc_macro]
pub fn exported_module(module_path: TokenStream) -> TokenStream {
    let module_path = parse_macro_input!(module_path as syn::Path);
    TokenStream::from(quote::quote! {
        #module_path::rawr_module_generate()
    })
}

/// Macro to combine a _plugin module_ into an existing module.
///
/// Functions and variables in the plugin module overrides any existing similarly-named
/// functions and variables in the target module.
///
/// This call is intended to be used within the [`def_package!`][crate::def_package] macro to define
/// a custom package based on a plugin module.
///
/// All sub-modules, if any, in the plugin module are _flattened_ and their functions/variables
/// registered at the top level because packages require so.
///
/// The text string name in the second parameter can be anything and is reserved for future use;
/// it is recommended to be an ID string that uniquely identifies the plugin module.
///
/// # Usage
///
/// ```
/// # use rawr::package::Compiler;
/// # use rawr::{Engine, Module, EvalAltResult};
/// use rawr::plugin::*;
///
/// #[export_module]
/// mod my_plugin_module {
///     pub fn foo(x: i64) -> i64 { x * 2 }
///     pub fn bar() -> i64 { 21 }
/// }
///
/// # fn main() -> Result<(), rawr::package::eval::Error> {
/// let mut engine = Engine::new();
///
/// let mut module = Module::new();
/// combine_with_exported_module!(&mut module, "my_plugin_module_ID", my_plugin_module);
///
/// engine.register_global_module(module.into());
///
/// assert_eq!(Compiler::new(&engine).eval::<i64>("foo(bar())")?, 42);
/// # Ok(())
/// # }
/// ```
#[proc_macro]
pub fn combine_with_exported_module(args: TokenStream) -> TokenStream {
    match crate::register::parse_register_macro(args) {
        Ok((module_expr, _export_name, module_path)) => TokenStream::from(quote! {
            #module_path::rawr_generate_into_module(#module_expr, true)
        }),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Attribute, when put on a Rust function, turns it into a _plugin function_.
///
/// # Deprecated
///
/// This macro is deprecated as it performs no additional value.
///
/// This method will be removed in the next major version.
#[deprecated(since = "1.18.0")]
#[proc_macro_attribute]
pub fn export_fn(args: TokenStream, input: TokenStream) -> TokenStream {
    let mut output = quote! {
        #[allow(clippy::needless_pass_by_value)]
    };
    output.extend(proc_macro2::TokenStream::from(input.clone()));

    let parsed_params = match crate::attrs::outer_item_attributes(args.into(), "export_fn") {
        Ok(args) => args,
        Err(err) => return err.to_compile_error().into(),
    };
    let mut function_def = parse_macro_input!(input as function::ExportedFn);

    if !function_def.cfg_attrs().is_empty() {
        return syn::Error::new(
            function_def.cfg_attrs()[0].span(),
            "`cfg` attributes are not allowed for `export_fn`",
        )
        .to_compile_error()
        .into();
    }

    if let Err(e) = function_def.set_params(parsed_params) {
        return e.to_compile_error().into();
    }

    // This function is deprecated and does not have custom root support
    let root: Path = syn::parse_quote!(::rawr_runtime);

    output.extend(function_def.generate(&root));
    TokenStream::from(output)
}

/// Macro to register a _plugin function_ (defined via [`#[export_fn]`][macro@export_fn]) into an `Engine`.
///
/// # Deprecated
///
/// This macro is deprecated as it performs no additional value.
///
/// This method will be removed in the next major version.
#[deprecated(since = "1.18.0")]
#[proc_macro]
pub fn register_exported_fn(args: TokenStream) -> TokenStream {
    match crate::register::parse_register_macro(args) {
        Ok((engine_expr, export_name, rust_mod_path)) => {
            let gen_mod_path = crate::register::generated_module_path(&rust_mod_path);
            TokenStream::from(quote! {
                #engine_expr.register_fn(#export_name, #gen_mod_path::dynamic_result_fn)
            })
        }
        Err(e) => e.to_compile_error().into(),
    }
}

/// Macro to register a _plugin function_ into a Rawr `Module`.
///
/// # Deprecated
///
/// This macro is deprecated as it performs no additional value.
///
/// This method will be removed in the next major version.
#[deprecated(since = "1.18.0")]
#[proc_macro]
pub fn set_exported_fn(args: TokenStream) -> TokenStream {
    // This function is deprecated and does not have custom root support
    let root: Path = syn::parse_quote!(::rawr_runtime);

    match crate::register::parse_register_macro(args) {
        Ok((module_expr, export_name, rust_mod_path)) => {
            let gen_mod_path = crate::register::generated_module_path(&rust_mod_path);

            let mut tokens = quote! {
                let fx = #root::FuncRegistration::new(#export_name).with_namespace(#root::FnNamespace::Internal)
            };
            #[cfg(feature = "metadata")]
            tokens.extend(quote! {
                .with_params_info(#gen_mod_path::Token::PARAM_NAMES)
            });
            tokens.extend(quote! {
                ;
                #module_expr.set_fn_raw_with_options(fx, &#gen_mod_path::Token::param_types(), #gen_mod_path::Token().into());
            });
            tokens.into()
        }
        Err(e) => e.to_compile_error().into(),
    }
}

/// Macro to register a _plugin function_ into a Rawr `Module` and expose it globally.
///
/// # Deprecated
///
/// This macro is deprecated as it performs no additional value.
///
/// This method will be removed in the next major version.
#[deprecated(since = "1.18.0")]
#[proc_macro]
pub fn set_exported_global_fn(args: TokenStream) -> TokenStream {
    // This function is deprecated and does not have custom root support
    let root: Path = syn::parse_quote!(::rawr_runtime);

    match crate::register::parse_register_macro(args) {
        Ok((module_expr, export_name, rust_mod_path)) => {
            let gen_mod_path = crate::register::generated_module_path(&rust_mod_path);

            let mut tokens = quote! {
                let fx = #root::FuncRegistration::new(#export_name).with_namespace(#root::FnNamespace::Global)
            };
            #[cfg(feature = "metadata")]
            tokens.extend(quote! {
                .with_params_info(#gen_mod_path::Token::PARAM_NAMES)
            });
            tokens.extend(quote! {
                ;
                #module_expr.set_fn_raw_with_options(fx, &#gen_mod_path::Token::param_types(), #gen_mod_path::Token().into());
            });
            tokens.into()
        }
        Err(e) => e.to_compile_error().into(),
    }
}

/// Export an app's struct, its impl block or a free function to typed
/// scripts.
///
/// On a struct, it exports the type and its pub fields. On the struct's
/// impl block, it exports the pub methods and associated functions, with
/// their receivers. On a free function, it exports the function. Add each
/// export to a `rawr::Exports` and install it with `Engine::export`.
///
/// ```
/// #[derive(Clone)]
/// #[rawr_runtime::export]
/// pub struct Order {
///     pub customer: String,
///     pub items: i64,
/// }
///
/// #[rawr_runtime::export]
/// impl Order {
///     pub fn add(&mut self, n: i64) {
///         self.items += n;
///     }
/// }
///
/// #[rawr_runtime::export]
/// fn tax_rate(state: &str) -> f64 {
///     if state == "NY" { 0.08875 } else { 0.0 }
/// }
///
/// # fn main() -> Result<(), rawr::package::eval::Error> {
/// # use rawr::package::Compiler;
/// let mut shop = rawr::Exports::new("shop");
/// shop.add::<Order>().add::<tax_rate>();
/// let mut engine = rawr::Engine::new();
/// engine.export(shop)?;
///
/// let ast = Compiler::new(&engine).compile(
///     "use shop::{tax_rate, Order};
///      fn more(mut order: Order) -> i64 { order.add(2); order.items }",
/// )?;
/// let order = Order { customer: "Ada".into(), items: 1 };
/// let items: i64 = engine.call_fn(&mut rawr::Scope::new(), &ast, "more", (order,))?;
/// assert_eq!(items, 3);
/// # Ok(())
/// # }
/// ```
#[proc_macro_attribute]
pub fn export(args: TokenStream, input: TokenStream) -> TokenStream {
    let args: proc_macro2::TokenStream = args.into();
    if !args.is_empty() {
        return syn::Error::new(args.span(), "`#[rawr_runtime::export]` takes no arguments")
            .to_compile_error()
            .into();
    }
    let item = parse_macro_input!(input as syn::Item);
    export::expand(item).into()
}

/// Macro to implement the [`CustomType`] trait.
///
/// # Usage
///
/// ```
/// use rawr::{CustomType, TypeBuilder};
///
/// #[derive(Clone, CustomType)]
/// struct MyType {
///     foo: i64,
///     bar: bool,
///     baz: String
/// }
/// ```
#[proc_macro_derive(CustomType, attributes(rawr_type,))]
pub fn derive_custom_type(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let expanded = custom_type::derive_custom_type_impl(input);
    expanded.into()
}

/// Macro to automatically expose a Rust function, type-def or use statement as `pub` when under the
/// `internals` feature.
///
/// If the `internals` feature is not enabled, the item will be exposed as `pub(crate)`.
///
/// In order to avoid confusion, there must not be any visibility modifier on the item.
#[proc_macro_attribute]
pub fn expose_under_internals(args: TokenStream, input: TokenStream) -> TokenStream {
    let args: proc_macro2::TokenStream = args.into();
    let input: proc_macro2::TokenStream = input.into();

    if !args.is_empty() {
        return syn::Error::new(
            args.span(),
            "`expose_under_internals` cannot have arguments.",
        )
        .to_compile_error()
        .into();
    }

    // Functions
    if let Ok(mut item) = syn::parse2::<syn::ItemFn>(input.clone()) {
        match item.vis {
            syn::Visibility::Inherited => (),
            _ => {
                return syn::Error::new(
                    item.vis.span(),
                    "Function with `expose_under_internals` must not have any visibility.",
                )
                .to_compile_error()
                .into();
            }
        }

        item.vis = syn::parse2(quote! { pub }).unwrap();

        let mut result = quote! {
            #[cfg(feature = "internals")]
            #item
        };

        item.vis = syn::parse2(quote! { pub(crate) }).unwrap();

        result.extend(quote! {
            #[cfg(not(feature = "internals"))]
            #item
        });

        return result.into();
    }

    // Type-def's
    if let Ok(mut item) = syn::parse2::<syn::ItemType>(input.clone()) {
        match item.vis {
            syn::Visibility::Inherited => (),
            _ => {
                return syn::Error::new(
                    item.vis.span(),
                    "`type` definitions with `expose_under_internals` must not have any visibility.",
                )
                .to_compile_error()
                .into();
            }
        }

        item.vis = syn::parse2(quote! { pub }).unwrap();

        let mut result = quote! {
            #[cfg(feature = "internals")]
            #item
        };

        item.vis = syn::parse2(quote! { pub(crate) }).unwrap();

        result.extend(quote! {
            #[cfg(not(feature = "internals"))]
            #item
        });

        return result.into();
    }

    // Use statements
    if let Ok(mut item) = syn::parse2::<syn::ItemUse>(input.clone()) {
        match item.vis {
            syn::Visibility::Inherited => (),
            _ => {
                return syn::Error::new(
                    item.vis.span(),
                    "`use` statements with `expose_under_internals` must not have any visibility.",
                )
                .to_compile_error()
                .into();
            }
        }

        item.vis = syn::parse2(quote! { pub }).unwrap();

        let mut result = quote! {
            #[cfg(feature = "internals")]
            #item
        };

        item.vis = syn::parse2(quote! { pub(crate) }).unwrap();

        result.extend(quote! {
            #[cfg(not(feature = "internals"))]
            #item
        });

        return result.into();
    }

    syn::Error::new(input.span(), "Cannot use `expose_under_internals` here.")
        .to_compile_error()
        .into()
}
