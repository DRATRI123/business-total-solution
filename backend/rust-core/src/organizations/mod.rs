mod access;
mod settings;
pub(crate) mod support;

use crate::prelude::*;

pub fn router() -> OpenApiRouter<AppState> {
    settings::router().merge(access::router())
}
