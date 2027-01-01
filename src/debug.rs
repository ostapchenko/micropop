//! `Debug` for types that must not be shown, or that have parts without it.

/// Gives each type a `Debug` that shows its name only. Derive it instead when no part holds a
/// key or what was said, asked, answered or translated.
macro_rules! debug_name_only {
    ($($name:ident $(<$life:lifetime>)?),+ $(,)?) => {$(
        impl ::std::fmt::Debug for $name $(<$life>)? {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }
    )+};
}

pub(crate) use debug_name_only;
