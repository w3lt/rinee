//! The `wire!` macro: a listing of named types, symbol tables and roots,
//! from which it generates each type's codec and each root's descriptor
//! (design §12.1).
//!
//! ```text
//! wire! {
//!     tables [Words];
//!     root Doc for test::Doc { text: Text, items: Seq<Item> } limits { nodes: 10, depth: 8, alloc: 100 }
//!     struct Point for test::Point { x: Nat<u16>, y: Nat<u16> }
//!     enum Item for test::Item {
//!         0 Leaf(n: Nat<u8>),
//!         1 Pair { name: Str, next: Opt<Boxed<Item>> },
//!         2 Unit,
//!     }
//! }
//! ```
//!
//! - A `struct` is a `prod` of its fields, in order; an `enum` is a `sum`
//!   whose alternative `tag` is the `prod` of the variant's fields. Tags are
//!   explicit and must count up from 0.
//! - Named types are referred to by `ref`, numbered in the order they are
//!   listed; their names, and the tables', are what the descriptor carries.
//! - A root's first part is its text ([`Text`](super::codec::Text)), which
//!   its spans refer to.
//! - The encoder destructures without `..` and matches without a wildcard,
//!   and the decoder builds every field, so a field or variant the listing
//!   doesn't name, or names with a codec of another Rust type, doesn't
//!   compile.

macro_rules! wire {
    (@items [$($names:ident)*]) => {
        /// The named types, in the order `ref` numbers them.
        const NAMES: &[&str] = &[$(stringify!($names)),*];

        /// Every named type, with its definition.
        fn named_types() -> Vec<(&'static str, $crate::wire::codec::Ty)> {
            vec![$((stringify!($names), $names::body())),*]
        }
    };

    (@items [$($names:ident)*]
        tables [$($table:ty),* $(,)?];
        $($rest:tt)*
    ) => {
        /// Every symbol table, with its names.
        fn tables() -> Vec<(&'static str, Vec<&'static str>)> {
            vec![$((<$table as $crate::wire::codec::Table>::NAME, <$table as $crate::wire::codec::Table>::names())),*]
        }

        // Each table's index is its place in the list.
        const _: () = {
            let indices: &[u64] = &[$(<$table as $crate::wire::codec::Table>::INDEX),*];
            let mut i = 0;
            while i < indices.len() {
                assert!(indices[i] == i as u64, "a table's INDEX is not its place in the list");
                i += 1;
            }
        };

        wire!(@items [$($names)*] $($rest)*);
    };

    (@items [$($names:ident)*]
        root $name:ident for $($path:ident)::+ { $text:ident: Text, $($field:ident: $codec:ty),* $(,)? }
        limits { nodes: $nodes:expr, depth: $depth:expr, alloc: $alloc:expr $(,)? }
        $($rest:tt)*
    ) => {
        /// A root: a schema of its own, sharing the listing's named types
        /// and tables.
        pub(crate) struct $name;

        impl $name {
            pub(crate) const LIMITS: $crate::wire::codec::Limits =
                $crate::wire::codec::Limits { nodes: $nodes, depth: $depth, alloc: $alloc };

            /// The root type: its text, then its parts.
            fn ty() -> $crate::wire::codec::Ty {
                $crate::wire::codec::Ty::Prod(vec![
                    <$crate::wire::codec::Text as $crate::wire::codec::Codec>::ty(),
                    $(<$codec as $crate::wire::codec::Codec>::ty()),*
                ])
            }

            /// Its schema's descriptor.
            pub(crate) fn descriptor() -> Vec<u8> {
                $crate::wire::codec::descriptor(&named_types(), &tables(), &Self::ty(), Self::LIMITS)
            }

            /// A value's payload (Lean: `encodePayload`).
            pub(crate) fn encode(v: &$($path)::+) -> Vec<u8> {
                let $($path)::+ { $text, $($field),* } = v;
                let mut out = Vec::new();
                <$crate::wire::codec::Text as $crate::wire::codec::Codec>::put($text, &mut out);
                $(<$codec as $crate::wire::codec::Codec>::put($field, &mut out);)*
                out
            }

            /// The value of a payload, and what decoding it charged (Lean:
            /// `decodePayload`).
            pub(crate) fn decode(
                bytes: &[u8],
                limits: $crate::wire::codec::Limits,
                weight: $crate::wire::codec::Weight,
            ) -> Result<($($path)::+, $crate::wire::codec::Usage), $crate::wire::codec::Error> {
                $crate::wire::codec::Reader::new(bytes, limits, weight).root(|r, d| {
                    Ok($($path)::+ {
                        $text: r.value::<$crate::wire::codec::Text>(d)?,
                        $($field: r.value::<$codec>(d)?),*
                    })
                })
            }
        }

        wire!(@items [$($names)*] $($rest)*);
    };

    (@items [$($names:ident)*]
        struct $name:ident for $($path:ident)::+ { $($field:ident: $codec:ty),* $(,)? }
        $($rest:tt)*
    ) => {
        pub(crate) struct $name;

        impl $name {
            /// Its definition: the product of its fields.
            fn body() -> $crate::wire::codec::Ty {
                $crate::wire::codec::Ty::Prod(vec![$(<$codec as $crate::wire::codec::Codec>::ty()),*])
            }
        }

        impl $crate::wire::codec::Codec for $name {
            type T = $($path)::+;
            const MIN: u64 = 0;
            fn ty() -> $crate::wire::codec::Ty {
                $crate::wire::codec::Ty::Ref($crate::wire::codec::index(NAMES, stringify!($name)))
            }
            fn put(v: &Self::T, out: &mut Vec<u8>) {
                let $($path)::+ { $($field),* } = v;
                $(<$codec as $crate::wire::codec::Codec>::put($field, out);)*
            }
            fn step(r: &mut $crate::wire::codec::Reader<'_>, d: u64) -> Result<Self::T, $crate::wire::codec::Error> {
                r.enter(d, |r, d| Ok($($path)::+ { $($field: r.value::<$codec>(d)?),* }))
            }
        }

        wire!(@items [$($names)* $name] $($rest)*);
    };

    (@items [$($names:ident)*]
        enum $name:ident for $($path:ident)::+ {
            $($tag:literal $variant:ident
                $(( $($tuple:ident: $tcodec:ty),* ))?
                $({ $($field:ident: $fcodec:ty),* })?
            ),* $(,)?
        }
        $($rest:tt)*
    ) => {
        pub(crate) struct $name;

        const _: () = {
            type Of = $($path)::+;

            // Tags count up from 0, in the order the descriptor lists the
            // alternatives.
            let tags: &[u64] = &[$($tag),*];
            let mut i = 0;
            while i < tags.len() {
                assert!(tags[i] == i as u64, "tags must count up from 0");
                i += 1;
            }

            impl $name {
                /// Its definition: a sum of each variant's product of fields.
                fn body() -> $crate::wire::codec::Ty {
                    $crate::wire::codec::Ty::Sum(vec![$(
                        $crate::wire::codec::Ty::Prod(vec![
                            $($(<$tcodec as $crate::wire::codec::Codec>::ty()),*)?
                            $($(<$fcodec as $crate::wire::codec::Codec>::ty()),*)?
                        ])
                    ),*])
                }
            }

            impl $crate::wire::codec::Codec for $name {
                type T = Of;
                const MIN: u64 = 0;
                fn ty() -> $crate::wire::codec::Ty {
                    $crate::wire::codec::Ty::Ref($crate::wire::codec::index(NAMES, stringify!($name)))
                }
                fn put(v: &Of, out: &mut Vec<u8>) {
                    match v {
                        $(Of::$variant $(( $($tuple),* ))? $({ $($field),* })? => {
                            $crate::wire::codec::put_nat($tag, out);
                            $($(<$tcodec as $crate::wire::codec::Codec>::put($tuple, out);)*)?
                            $($(<$fcodec as $crate::wire::codec::Codec>::put($field, out);)*)?
                        })*
                    }
                }
                fn step(r: &mut $crate::wire::codec::Reader<'_>, d: u64) -> Result<Of, $crate::wire::codec::Error> {
                    r.enter(d, |r, d| match r.read_nat()? {
                        $($tag => r.enter(d, |r, d| {
                            let _ = (&r, d);
                            Ok(Of::$variant
                                $(( $(r.value::<$tcodec>(d)?),* ))?
                                $({ $($field: r.value::<$fcodec>(d)?),* })?)
                        }),)*
                        _ => Err($crate::wire::codec::Error::BadTag),
                    })
                }
            }
        };

        wire!(@items [$($names)* $name] $($rest)*);
    };

    ($($listing:tt)*) => {
        wire!(@items [] $($listing)*);
    };
}

pub(crate) use wire;
