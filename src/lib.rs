#![forbid(unsafe_code)]
//! Pécule: self-hosted household finances.

rust_i18n::i18n!("locales", fallback = "en");

pub mod agent;
pub mod auth;
pub mod cli;
pub mod config;
pub mod db;
pub mod domain;
pub mod evening;
pub mod export;
pub mod format;
pub mod i18n;
pub mod mail;
pub mod modules;
pub mod picture;
pub mod prices;
pub mod reminders;
pub mod simulators;
pub mod state;
pub mod two_factor;
pub mod wealth;
pub mod web;
pub mod worker;
