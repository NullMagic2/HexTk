//! Module: hex_toolkit.tests.verify_gtk.s02.support
//! Purpose: Close the X connections a gtk3-s02 test opened when it ends.
//! Created: 2026-11-30
//! Architecture: The s02 modules run last in verify_gtk; scenes whose connections outlive their
//! test pushed the shared xvfb-run server past its client limit (SetupRejected). Closer closes
//! every display of a scene's runtime when dropped (declare it right after the scene).

use crate::sweep::Scene;
use hex_toolkit::application::ApplicationRuntime;

pub struct Closer(ApplicationRuntime);

impl Closer {
    pub fn new(scene: &Scene) -> Self {
        Self(scene.runtime().clone())
    }

    pub fn runtime(runtime: &ApplicationRuntime) -> Self {
        Self(runtime.clone())
    }
}

impl Drop for Closer {
    fn drop(&mut self) {
        for display in self.0.display_manager().list_displays() {
            display.close();
        }
    }
}
