//! Shared JSON representation rules for requests and replies.
use serde::Deserialize;
// Serde also accepts externally tagged objects for unit variants. Wire
// discriminants must be strings, including JSON-escaped spellings.
pub(super) fn string_enum<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    struct Name<T>(std::marker::PhantomData<T>);
    impl<'de, T: serde::de::DeserializeOwned> serde::de::Visitor<'de> for Name<T> {
        type Value = T;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a string enum name")
        }
        fn visit_str<E: serde::de::Error>(self, name: &str) -> Result<T, E> {
            T::deserialize(serde::de::value::StrDeserializer::new(name))
        }
    }
    d.deserialize_str(Name(std::marker::PhantomData))
}

// Serde structs also accept positional sequences. The wire format only
// permits objects here. Delegate field decoding without building a JSON tree.
pub(super) fn object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<T, D::Error> {
    struct Object<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Object<T> {
        type Value = T;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a JSON object")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<T, M::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(Object(std::marker::PhantomData))
}

pub(super) fn optional_object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    object(d).map(Some)
}

/// An omitted field is optional. A present field cannot be null.
pub(super) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(bound(deserialize = "T: serde::de::DeserializeOwned"))]
pub(super) struct Name<T>(#[serde(deserialize_with = "string_enum")] pub(super) T);

pub(super) fn names<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(
    d: D,
) -> Result<Vec<T>, D::Error> {
    Ok(Vec::<Name<T>>::deserialize(d)?
        .into_iter()
        .map(|n| n.0)
        .collect())
}

pub(super) fn nullable_name<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Ok(Option::<Name<T>>::deserialize(d)?.map(|n| n.0))
}

#[derive(Deserialize)]
pub(super) struct Object<T>(
    #[serde(
        deserialize_with = "object",
        bound(deserialize = "T: Deserialize<'de>")
    )]
    pub(super) T,
);
