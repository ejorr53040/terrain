//! terrain-cirro [--socket PATH]: the Cirrocumulus Node as a block with its VMs as
//! boxes, polled from the Node agent's socket. Right-click a box to park or wake
//! it (with hands: terrain-desktop's long press).

// ponytail: borrows terrain-blocks' look by path; move it to a shared crate when a
// third app wants it.
#[path = "../../terrain-blocks/src/look.rs"]
#[allow(dead_code)]
mod look;

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui::{self, RichText};
use terrain_cirro::{Cluster, Command, Poll, VmBox, VmState, client};

const POLL: Duration = Duration::from_secs(1);
const BOX_WIDTH: f32 = 170.0;
const NODE_WIDTH: f32 = 4.0 * (BOX_WIDTH + 30.0);

fn main() -> eframe::Result {
    let mut args = std::env::args().skip(1);
    let socket = match (args.next().as_deref(), args.next()) {
        (Some("--socket"), Some(path)) => PathBuf::from(path),
        (None, _) => PathBuf::from("/run/cirro/agent.sock"),
        _ => {
            eprintln!("usage: terrain-cirro [--socket PATH]");
            std::process::exit(2);
        }
    };
    eframe::run_native(
        "terrain-cirro",
        eframe::NativeOptions::default(),
        Box::new(|cc| {
            look::install(&cc.egui_ctx);
            let (polls, polled) = mpsc::channel();
            let (ctx, poll_socket) = (cc.egui_ctx.clone(), socket.clone());
            std::thread::spawn(move || {
                while polls.send(client::poll(&poll_socket)).is_ok() {
                    ctx.request_repaint();
                    std::thread::sleep(POLL);
                }
            });
            let (answers, answered) = mpsc::channel();
            Ok(Box::new(App {
                socket,
                cluster: Cluster::default(),
                polled,
                answers,
                answered,
                scene: egui::Rect::from_min_size(
                    egui::pos2(-40.0, -40.0),
                    egui::vec2(NODE_WIDTH + 120.0, 600.0),
                ),
            }))
        }),
    )
}

struct App {
    socket: PathBuf,
    cluster: Cluster,
    polled: mpsc::Receiver<Result<Poll, String>>,
    answers: mpsc::Sender<(String, Result<(), String>)>,
    answered: mpsc::Receiver<(String, Result<(), String>)>,
    scene: egui::Rect,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        while let Ok(poll) = self.polled.try_recv() {
            self.cluster.update(poll);
        }
        while let Ok((vm, answer)) = self.answered.try_recv() {
            self.cluster.answered(&vm, answer);
        }
        let mut requested = None;
        egui::CentralPanel::default().show(ui, |ui| {
            let mut scene = self.scene;
            egui::Scene::new()
                .zoom_range(0.1..=3.0)
                .show(ui, &mut scene, |ui| {
                    requested = node_block(ui, &self.cluster)
                });
            self.scene = scene;
        });
        if let Some((vm, command)) = requested {
            self.cluster.request(&vm, command);
            let (socket, answers, ctx) =
                (self.socket.clone(), self.answers.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let _ = answers.send((vm.clone(), client::act(&socket, &vm, command)));
                ctx.request_repaint();
            });
        }
    }
}

/// The Node block with its VM boxes stacked under its header; returns the command
/// picked from a box's menu.
fn node_block(ui: &mut egui::Ui, cluster: &Cluster) -> Option<(String, Command)> {
    let p = look::palette(ui);
    let node = cluster.node();
    let mut picked = None;
    ui.scope(|ui| {
        if node.unreachable.is_some() {
            ui.multiply_opacity(0.45);
        }
        look::block(p.inset, p.border_strong, 14).show(ui, |ui| {
            ui.set_width(NODE_WIDTH);
            ui.horizontal(|ui| {
                look::icon(ui, look::library_icon(Some("vm")), 3.0);
                ui.label(RichText::new("Node").font(look::bold(20.0)));
                ui.label(RichText::new(node_rates(cluster)).color(p.dim));
            });
            if let Some(e) = &node.unreachable {
                ui.label(RichText::new(format!("agent not reachable: {e}")).color(p.err));
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(14.0, 14.0);
                if node.vms.is_empty() {
                    ui.label(RichText::new("no VMs").color(p.dim));
                }
                for vm in &node.vms {
                    if let Some(command) = vm_box(ui, vm, &p) {
                        picked = Some((vm.name.clone(), command));
                    }
                }
            });
        });
    });
    picked
}

fn node_rates(cluster: &Cluster) -> String {
    match cluster.node().rates {
        Some(r) => format!(
            "CPU {:.1}%  MEM {}/{}  NET {}/s in, {}/s out",
            r.cpu_percent,
            bytes(r.memory_used_bytes),
            bytes(r.memory_total_bytes),
            bytes(r.rx_per_sec),
            bytes(r.tx_per_sec)
        ),
        None => "sampling…".into(),
    }
}

fn vm_box(ui: &mut egui::Ui, vm: &VmBox, p: &look::Palette) -> Option<Command> {
    let (fill, edge, status) = match vm.state {
        VmState::Running => (p.surface, p.ok, "running".to_string()),
        VmState::Parked => (p.inset, p.b5, "❄ parked".to_string()),
        VmState::Ended(reason) => (
            p.inset,
            p.border_strong,
            format!("ended: {}", reason.as_str()),
        ),
    };
    let shown = ui
        .scope(|ui| {
            ui.multiply_opacity(vm.opacity);
            look::block(fill, edge, 10).show(ui, |ui| {
                ui.set_width(BOX_WIDTH);
                // The wrapped row's layout would lay the labels out sideways.
                ui.vertical(|ui| {
                    ui.label(RichText::new(&vm.name).font(look::bold(16.0)));
                    ui.label(RichText::new(status).color(p.dim));
                    let usage = match (vm.cpu_percent, vm.memory_bytes) {
                        (Some(cpu), Some(mem)) => {
                            format!("{cpu:.1}%  {}/{} MiB", mem >> 20, vm.mem_mib)
                        }
                        _ => format!("–  {} MiB", vm.mem_mib),
                    };
                    ui.label(usage);
                    if let Some(note) = &vm.note {
                        ui.label(RichText::new(note).color(p.link));
                    }
                });
            })
        })
        .inner
        .response;
    let mut picked = None;
    if let Some(command) = vm.command {
        ui.interact(shown.rect, ui.id().with(&vm.name), egui::Sense::click())
            .context_menu(|ui| {
                let label = match command {
                    Command::Park => "Park",
                    Command::Wake => "Wake",
                };
                if ui.button(RichText::new(label).size(18.0)).clicked() {
                    picked = Some(command);
                    ui.close();
                }
            });
    }
    picked
}

fn bytes(n: u64) -> String {
    match n {
        n if n >= 1 << 30 => format!("{:.1} GiB", n as f64 / (1u64 << 30) as f64),
        n if n >= 1 << 20 => format!("{:.1} MiB", n as f64 / (1u64 << 20) as f64),
        n if n >= 1 << 10 => format!("{:.1} KiB", n as f64 / 1024.0),
        n => format!("{n} B"),
    }
}
