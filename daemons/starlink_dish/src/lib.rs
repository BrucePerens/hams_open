// SPDX-License-Identifier: AGPL-3.0-or-later
//! Client for the Starlink dish's local gRPC API (`SpaceX.API.Device.Device/Handle`, h2c on
//! 192.168.100.1:9200). Only the few messages this crate needs are coded, by field number, from the
//! schema the dish itself serves through gRPC reflection.
pub mod dish;
pub mod grpc;
pub mod wire;

pub use dish::{Config, Dish, SnowMelt, Status};
pub use grpc::Error;
