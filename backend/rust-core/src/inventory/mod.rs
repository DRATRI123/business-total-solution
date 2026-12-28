mod adjustments;
pub(crate) mod lines;
mod stock_list;
mod transfers;

use crate::prelude::*;

pub fn router() -> OpenApiRouter<AppState> {
    stock_list::router().merge(adjustments::router()).merge(transfers::router())
}
