mod catalog;
mod categories;
mod items;

use crate::prelude::*;

pub fn router() -> OpenApiRouter<AppState> {
    items::router().merge(categories::router()).merge(catalog::router())
}
