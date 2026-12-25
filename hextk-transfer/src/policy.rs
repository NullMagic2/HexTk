//! Module: hextk_transfer.policy
//! Purpose: Define directional sharing policies, global/session intersection, and revocation diffs.
//! Created: 2026-12-25
//! Architecture: Pure data contracts shared by TransferSession, SelectionBroker, TransferPortal,
//! and RemoteSurfaceView so global Off always wins while per-session toggles preserve direction.

#![deny(unsafe_code)]

const DIR_BIT_HOST_TO_GUEST: u8 = 0b01;
const DIR_BIT_GUEST_TO_HOST: u8 = 0b10;

/// One concrete transfer direction across the host/peer boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum TransferDirection {
    HostToGuest,
    GuestToHost,
}

/// Logical data channel governed independently by SharingPolicy.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ShareChannel {
    Clipboard,
    Files,
    DragAndDrop,
}

/// Permitted transfer directions for one channel; forms a meet-semilattice under intersect.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum ShareDirection {
    Disabled,
    HostToGuest,
    GuestToHost,
    #[default]
    Bidirectional,
}

impl ShareDirection {
    pub const ALL: [Self; 4] = [
        Self::Disabled,
        Self::HostToGuest,
        Self::GuestToHost,
        Self::Bidirectional,
    ];

    const fn bits(self) -> u8 {
        match self {
            Self::Disabled => 0,
            Self::HostToGuest => DIR_BIT_HOST_TO_GUEST,
            Self::GuestToHost => DIR_BIT_GUEST_TO_HOST,
            Self::Bidirectional => DIR_BIT_HOST_TO_GUEST | DIR_BIT_GUEST_TO_HOST,
        }
    }

    const fn from_bits(bits: u8) -> Self {
        match bits & (DIR_BIT_HOST_TO_GUEST | DIR_BIT_GUEST_TO_HOST) {
            0 => Self::Disabled,
            DIR_BIT_HOST_TO_GUEST => Self::HostToGuest,
            DIR_BIT_GUEST_TO_HOST => Self::GuestToHost,
            _ => Self::Bidirectional,
        }
    }

    pub const fn is_disabled(self) -> bool {
        matches!(self, Self::Disabled)
    }

    pub const fn allows_host_to_guest(self) -> bool {
        self.bits() & DIR_BIT_HOST_TO_GUEST != 0
    }

    pub const fn allows_guest_to_host(self) -> bool {
        self.bits() & DIR_BIT_GUEST_TO_HOST != 0
    }

    pub const fn allows(self, direction: TransferDirection) -> bool {
        match direction {
            TransferDirection::HostToGuest => self.allows_host_to_guest(),
            TransferDirection::GuestToHost => self.allows_guest_to_host(),
        }
    }

    pub const fn intersect(self, other: Self) -> Self {
        Self::from_bits(self.bits() & other.bits())
    }

    pub const fn with_host_to_guest(self, allowed: bool) -> Self {
        let bits = if allowed {
            self.bits() | DIR_BIT_HOST_TO_GUEST
        } else {
            self.bits() & !DIR_BIT_HOST_TO_GUEST
        };
        Self::from_bits(bits)
    }

    pub const fn with_guest_to_host(self, allowed: bool) -> Self {
        let bits = if allowed {
            self.bits() | DIR_BIT_GUEST_TO_HOST
        } else {
            self.bits() & !DIR_BIT_GUEST_TO_HOST
        };
        Self::from_bits(bits)
    }
}

/// Global or per-session sharing policy separating master enablement from per-channel direction.
/// Toggling enabled false to true preserves clipboard, files, and drag_and_drop directions.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct SharingPolicy {
    pub enabled: bool,
    pub clipboard: ShareDirection,
    pub files: ShareDirection,
    pub drag_and_drop: ShareDirection,
}

impl Default for SharingPolicy {
    fn default() -> Self {
        Self::bidirectional()
    }
}

impl SharingPolicy {
    pub const fn bidirectional() -> Self {
        Self {
            enabled: true,
            clipboard: ShareDirection::Bidirectional,
            files: ShareDirection::Bidirectional,
            drag_and_drop: ShareDirection::Bidirectional,
        }
    }

    pub const fn disabled() -> Self {
        Self {
            enabled: false,
            clipboard: ShareDirection::Disabled,
            files: ShareDirection::Disabled,
            drag_and_drop: ShareDirection::Disabled,
        }
    }

    pub const fn host_to_guest_only() -> Self {
        Self {
            enabled: true,
            clipboard: ShareDirection::HostToGuest,
            files: ShareDirection::HostToGuest,
            drag_and_drop: ShareDirection::HostToGuest,
        }
    }

    pub const fn guest_to_host_only() -> Self {
        Self {
            enabled: true,
            clipboard: ShareDirection::GuestToHost,
            files: ShareDirection::GuestToHost,
            drag_and_drop: ShareDirection::GuestToHost,
        }
    }

    pub const fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub const fn with_clipboard(mut self, direction: ShareDirection) -> Self {
        self.clipboard = direction;
        self
    }

    pub const fn with_files(mut self, direction: ShareDirection) -> Self {
        self.files = direction;
        self
    }

    pub const fn with_drag_and_drop(mut self, direction: ShareDirection) -> Self {
        self.drag_and_drop = direction;
        self
    }

    pub const fn channel(self, channel: ShareChannel) -> ShareDirection {
        match channel {
            ShareChannel::Clipboard => self.clipboard,
            ShareChannel::Files => self.files,
            ShareChannel::DragAndDrop => self.drag_and_drop,
        }
    }

    pub const fn effective_channel(self, channel: ShareChannel) -> ShareDirection {
        if !self.enabled {
            return ShareDirection::Disabled;
        }
        self.channel(channel)
    }

    /// Resolve this policy by gating all channels to Disabled when enabled is false.
    pub const fn effective(self) -> Self {
        if !self.enabled {
            return Self::disabled();
        }
        self
    }

    /// Combine two policies so either side being disabled or stricter always wins.
    pub const fn intersect(self, other: Self) -> Self {
        if !self.enabled || !other.enabled {
            return Self::disabled();
        }
        Self {
            enabled: true,
            clipboard: self.clipboard.intersect(other.clipboard),
            files: self.files.intersect(other.files),
            drag_and_drop: self.drag_and_drop.intersect(other.drag_and_drop),
        }
    }

    pub const fn allows(self, channel: ShareChannel, direction: TransferDirection) -> bool {
        self.effective_channel(channel).allows(direction)
    }
}

/// Channels and directions that transitioned from allowed to disallowed between two policies.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct PolicyRevocation {
    pub clipboard_host_to_guest: bool,
    pub clipboard_guest_to_host: bool,
    pub files_host_to_guest: bool,
    pub files_guest_to_host: bool,
    pub drag_and_drop_host_to_guest: bool,
    pub drag_and_drop_guest_to_host: bool,
}

impl PolicyRevocation {
    pub const fn between(previous: SharingPolicy, next: SharingPolicy) -> Self {
        let prev = previous.effective();
        let curr = next.effective();
        Self {
            clipboard_host_to_guest: prev.clipboard.allows_host_to_guest()
                && !curr.clipboard.allows_host_to_guest(),
            clipboard_guest_to_host: prev.clipboard.allows_guest_to_host()
                && !curr.clipboard.allows_guest_to_host(),
            files_host_to_guest: prev.files.allows_host_to_guest()
                && !curr.files.allows_host_to_guest(),
            files_guest_to_host: prev.files.allows_guest_to_host()
                && !curr.files.allows_guest_to_host(),
            drag_and_drop_host_to_guest: prev.drag_and_drop.allows_host_to_guest()
                && !curr.drag_and_drop.allows_host_to_guest(),
            drag_and_drop_guest_to_host: prev.drag_and_drop.allows_guest_to_host()
                && !curr.drag_and_drop.allows_guest_to_host(),
        }
    }

    pub const fn any(self) -> bool {
        self.clipboard_host_to_guest
            || self.clipboard_guest_to_host
            || self.files_host_to_guest
            || self.files_guest_to_host
            || self.drag_and_drop_host_to_guest
            || self.drag_and_drop_guest_to_host
    }
}
