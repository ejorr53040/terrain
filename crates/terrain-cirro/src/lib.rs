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

/// How dim a parked VM's box is.
pub const PARKED_OPACITY: f32 = 0.6;

/// How long an Ended VM stays on its Node, fading.
pub const FADE_SECS: u64 = 10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VmState {
    Running,
    /// Snapshotted by a park; shown until its snapshot is removed.
    Parked,
    Ended(EndReason),
}

/// A cirro command a VM box's right-click menu offers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Park,
    Wake,
}

impl Command {
    /// The agent path that does it.
    pub fn path(self, vm: &str) -> String {
        match self {
            Command::Park => format!("/vms/{vm}/park"),
            Command::Wake => format!("/vms/{vm}/wake"),
        }
    }

    fn done(self, state: VmState) -> bool {
        matches!(
            (self, state),
            (Command::Park, VmState::Parked) | (Command::Wake, VmState::Running)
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
    /// 1 while it runs, [`PARKED_OPACITY`] while parked; an Ended VM fades to 0
    /// over [`FADE_SECS`].
    pub opacity: f32,
    pub command: Option<Command>,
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
    /// Requested commands not yet confirmed by a poll, by VM name, and whether
    /// the agent has answered yet.
    pending: HashMap<String, (Command, bool)>,
    /// The agent's answer to a VM's last failed command, until the next one.
    errors: HashMap<String, String>,
}

impl Cluster {
    pub fn update(&mut self, poll: Result<Poll, String>) {
        let poll = match poll {
            Ok(poll) => poll,
            Err(e) => {
                self.node.unreachable = Some(e);
                // Every command would fail the same way until the agent is back.
                for vm in &mut self.node.vms {
                    vm.command = None;
                }
                return;
            }
        };
        self.node.unreachable = None;
        self.node.rates = poll.stats.node.last().copied();
        let vms: Vec<VmBox> = poll
            .vms
            .iter()
            .filter_map(|info| {
                let (state, opacity) = match &info.ended {
                    None => (VmState::Running, 1.0),
                    Some(e) if e.reason == EndReason::Parked => (VmState::Parked, PARKED_OPACITY),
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
                    command: match state {
                        VmState::Running => Some(Command::Park),
                        VmState::Parked => Some(Command::Wake),
                        VmState::Ended(_) => None,
                    },
                    note: None,
                })
            })
            .collect();
        let old = std::mem::replace(&mut self.node.vms, vms);
        self.pending.retain(|name, (command, answered)| {
            match self.node.vms.iter().find(|vm| vm.name == *name) {
                Some(vm) => !command.done(vm.state),
                // The agent lists a VM it is starting nowhere, so mid-wake its old
                // box stays until the agent answers.
                None => match old.iter().find(|vm| vm.name == *name) {
                    Some(vm) if !*answered => {
                        self.node.vms.push(vm.clone());
                        true
                    }
                    _ => false,
                },
            }
        });
        self.notes();
    }

    /// The user asked for `command` on `vm`; it shows as pending from now.
    pub fn request(&mut self, vm: &str, command: Command) {
        self.errors.remove(vm);
        self.pending.insert(vm.to_string(), (command, false));
        self.notes();
    }

    /// The agent answered the request for `vm`. Success stays pending until a
    /// poll shows the change.
    pub fn answered(&mut self, vm: &str, answer: Result<(), String>) {
        match answer {
            Ok(()) => {
                if let Some((_, answered)) = self.pending.get_mut(vm) {
                    *answered = true;
                }
            }
            Err(e) => {
                self.pending.remove(vm);
                self.errors.insert(vm.to_string(), e);
                self.notes();
            }
        }
    }

    fn notes(&mut self) {
        for vm in &mut self.node.vms {
            vm.note = self
                .errors
                .get(&vm.name)
                .cloned()
                .or(match self.pending.get(&vm.name) {
                    Some((Command::Park, _)) => Some("parking…".into()),
                    Some((Command::Wake, _)) => Some("waking…".into()),
                    None => None,
                });
        }
    }

    pub fn node(&self) -> &NodeBlock {
        &self.node
    }
}
