//! Module: hex_toolkit.tests.verify_v12_tree
//! Purpose: Verify tree/list models, proxies, tree and icon views and cell renderers.
//! Created: 2026-11-13
//! Architecture: External tests drive the public crate API the way a GTK application would;
//! widget scenarios needing allocation or native events run on the Xvfb display supplied by
//! the verification runner. Each submodule owns one area of the v12-tree cluster.

#[path = "verify_v12_tree/common.rs"]
mod common;

#[path = "verify_v12_tree/store.rs"]
mod v12_store;

#[path = "verify_v12_tree/proxy.rs"]
mod v12_proxy;
