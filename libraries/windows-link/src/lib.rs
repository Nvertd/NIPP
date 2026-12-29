//! Replaces Microsoft's `windows-link`, which needs `dlltool` and an assembler
//! when building with Rust's GNU tools. This one links to the import libraries
//! that Microsoft publishes ready-made, so NIPP builds with nothing but Rust.
#![no_std]

/// Defines an external function to import, as in Microsoft's `windows-targets`.
#[macro_export]
macro_rules! link {
    ($library:literal $abi:literal $($link_name:literal)? fn $($function:tt)*) => (
        #[cfg_attr(windows, link(name = "windows.0.53.0"))]
        unsafe extern $abi {
            $(#[link_name=$link_name])?
            pub fn $($function)*;
        }
    )
}
