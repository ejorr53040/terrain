//! A Cirrocumulus Node as a block with its VMs as boxes: the Cluster model the
//! egui view draws, fed by polls of the Node agent's socket.

pub mod client;

use std::collections::HashMap;

use cirro_proto::{EndReason, NodeRates, Stats, VmInfo};

/// One poll of the agent: `GET /stats` and `GET /vms?all=true`.
#[derive(Debug)]
pub struct Poll {
    pub stats: Stats,
    pub vms: Vec<VmInfo>,
}

/// How long an Ended VM stays on its Node, fading.
pub const FADE_SECS: u64 = 10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VmState {
    Running,
    /// Snapshotted by a park; shown until its snapshot is removed.
    Parked,
    Ended(EndReason),
}

/// What a VM box's right-click menu offers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Park,
    Wake,
}

impl Action {
    /// The agent path that does it.
    pub fn path(self, vm: &str) -> String {
        match self {
            Action::Park => format!("/vms/{vm}/park"),
            Action::Wake => format!("/vms/{vm}/wake"),
        }
    }

    fn done(self, state: VmState) -> bool {
        matches!(
            (self, state),
            (Action::Park, VmState::Parked) | (Action::Wake, VmState::Running)
        )
    }
}

#[derive(Debug, Clone)]
pub struct VmBox {
    pub name: String,
    pub state: VmState,
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub mem_mib: u32,
    /// 1 while it runs or is parked; an Ended VM fades to 0 over [`FADE_SECS`].
    pub opacity: f32,
    pub action: Option<Action>,
    /// "parking…" or "waking…" until a poll confirms it, or the agent's error.
    pub note: Option<String>,
}

#[derive(Debug, Default)]
pub struct NodeBlock {
    /// `None` until the agent has two samples.
    pub rates: Option<NodeRates>,
    /// Why the last poll failed; the block keeps its last VMs, greyed.
    pub unreachable: Option<String>,
    pub vms: Vec<VmBox>,
}

#[derive(Debug, Default)]
pub struct Cluster {
    node: NodeBlock,
    /// Requested actions not yet confirmed by a poll, by VM name.
    pending: HashMap<String, Action>,
    /// The agent's answer to a VM's last failed action, until the next one.
    errors: HashMap<String, String>,
}

impl Cluster {
    pub fn update(&mut self, poll: Result<Poll, String>) {
        let poll = match poll {
            Ok(poll) => poll,
            Err(e) => {
                self.node.unreachable = Some(e);
                return;
            }
        };
        self.node.unreachable = None;
        self.node.rates = poll.stats.node.last().copied();
        self.node.vms = poll
            .vms
            .iter()
            .filter_map(|info| {
                let (state, opacity) = match &info.ended {
                    None => (VmState::Running, 1.0),
                    Some(e) if e.reason == EndReason::Parked => (VmState::Parked, 1.0),
                    Some(e) => {
                        let age = poll.stats.now.saturating_sub(e.at);
                        if age > FADE_SECS {
                            return None;
                        }
                        (
                            VmState::Ended(e.reason),
                            1.0 - age as f32 / FADE_SECS as f32,
                        )
                    }
                };
                let latest = poll
                    .stats
                    .vms
                    .iter()
                    .find(|s| s.info.name == info.name)
                    .and_then(|s| s.history.last());
                Some(VmBox {
                    name: info.name.clone(),
                    state,
                    cpu_percent: latest.map(|r| r.cpu_percent),
                    memory_bytes: latest.map(|r| r.memory_bytes),
                    mem_mib: info.mem_mib,
                    opacity,
                    action: match state {
                        VmState::Running => Some(Action::Park),
                        VmState::Parked => Some(Action::Wake),
                        VmState::Ended(_) => None,
                    },
                    note: None,
                })
            })
            .collect();
        let vms = &self.node.vms;
        self.pending.retain(|name, action| {
            vms.iter()
                .any(|vm| vm.name == *name && !action.done(vm.state))
        });
        self.notes();
    }

    /// The user asked for `action` on `vm`; it shows as pending from now.
    pub fn request(&mut self, vm: &str, action: Action) {
        self.errors.remove(vm);
        self.pending.insert(vm.to_string(), action);
        self.notes();
    }

    /// The agent answered the request for `vm`. Success stays pending until a
    /// poll shows the change.
    pub fn answered(&mut self, vm: &str, answer: Result<(), String>) {
        if let Err(e) = answer {
            self.pending.remove(vm);
            self.errors.insert(vm.to_string(), e);
            self.notes();
        }
    }

    fn notes(&mut self) {
        for vm in &mut self.node.vms {
            vm.note = self
                .errors
                .get(&vm.name)
                .cloned()
                .or(match self.pending.get(&vm.name) {
                    Some(Action::Park) => Some("parking…".into()),
                    Some(Action::Wake) => Some("waking…".into()),
                    None => None,
                });
        }
    }

    pub fn node(&self) -> &NodeBlock {
        &self.node
    }
}
