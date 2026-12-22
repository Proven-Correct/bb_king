//! Gives plain cargo builds the linker flags an extension module needs (on macOS,
//! `-undefined dynamic_lookup`). maturin passes them itself.
fn main() {
    pyo3_build_config::add_extension_module_link_args();
}
