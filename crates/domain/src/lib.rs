//! Pure business rules shared by the server and every offline client.
//! No I/O: if a rule affects money, tax, price or stock selection it lives here,
//! so an offline POS bill and a server invoice can never disagree.

pub mod batch;
pub mod channel;
pub mod credit;
pub mod gst;
pub mod identity;
pub mod numbering;
pub mod pricing;
