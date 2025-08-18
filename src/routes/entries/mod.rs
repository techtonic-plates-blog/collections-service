
use poem_openapi::OpenApi;
use query::EntryQueryApi;
use core::EntriesApi;

mod query;
mod core;
mod entries_types;



pub fn api() -> impl OpenApi {
    (EntriesApi, EntryQueryApi)
}