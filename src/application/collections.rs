use crate::{
    Result,
    domain::{Collection, CollectionKind, Id},
    storage::Store,
};

pub fn create(store: &Store) -> Result<Collection> {
    create_with_kind(store, CollectionKind::Images)
}

pub fn create_with_kind(store: &Store, kind: CollectionKind) -> Result<Collection> {
    store.insert_collection(Collection::new_with_kind(Store::new_id()?, kind))
}

pub fn duplicate(store: &Store, id: &Id) -> Result<Collection> {
    let mut copy = store.library()?.collection(id)?.clone();
    copy.id = Store::new_id()?;
    copy.revision = 1;
    let short: String = copy.name.chars().take(120).collect();
    copy.name = format!("Copy of {short}");
    store.insert_collection(copy)
}

pub fn save(store: &Store, collection: Collection) -> Result<Collection> {
    store.update_collection(collection)
}
