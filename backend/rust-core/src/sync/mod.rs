use crate::prelude::*;

mod devices;
mod pull;
mod push;
mod rejected;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(devices::list_devices, devices::register_device))
        .routes(routes!(devices::update_device))
        .routes(routes!(push::push_mutations))
        .routes(routes!(pull::pull_changes))
        .routes(routes!(pull::pull_stock))
        .routes(routes!(rejected::list_rejected_mutations))
        .routes(routes!(rejected::resolve_rejected_mutation))
}
