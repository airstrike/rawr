//! The process's setting as a universe runner.

/// Make this process a universe runner's (`rawr_import_vocabulary::universe`): a
/// generated universe runner calls it before it compiles a program, so it
/// names script types as the build that generated it did.
pub fn set() {
    rawr_import_vocabulary::universe::set();
}
