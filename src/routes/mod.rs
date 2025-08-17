
use poem_openapi::{OpenApi, Tags};

mod collections;
mod entries;


#[derive(Debug, Tags)]
#[allow(dead_code)]
pub enum ApiTags {
    Collections,
    Entries
}

pub struct RootApi;

#[OpenApi]
impl RootApi {
      #[oai(method = "get", path = "/healthcheck")]
      async fn healthcheck(&self) {

      }
}

pub fn api() -> impl OpenApi {
    (RootApi, collections::CollectionsApi, entries::EntriesApi)
}