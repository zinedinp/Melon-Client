//! Getting into a server.

mod client_info;
mod disconnect;
mod identity;
pub(crate) mod intention;
mod join;
mod report;
pub mod resolver;
pub(crate) mod transfer;
pub mod world_registries;

pub use client_info::ClientInfo;
pub use client_info::write_client_information;
pub use disconnect::{Disconnected, DisconnectionDetails, Failed, disconnection_details};
pub(crate) use disconnect::{after_login, failed_after_login};
pub use identity::Identity;
pub use join::{
    Auth, JoinInfo, ServerFlag, connect_and_join, join_lan_server, join_server, join_stream,
    join_transfer,
};
pub use join::{
    SharedWriter, configure_loop, play, read_login, read_pack_pop, read_pack_push, read_spawn_info,
};
pub(crate) use report::Phase;
pub use report::write_to as write_reports_to;
pub use transfer::{Cookies, TransferRequest, Transferred};
