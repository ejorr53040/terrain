use cirro_proto::EndReason;
use serde_json::{Value, json};
use terrain_cirro::{Cluster, Command, Poll, VmState};

/// One poll as the agent answers it: `vms` is `GET /vms?all=true`, and
/// `/stats` holds the ones still running with their histories.
fn poll(now: u64, vms: Value) -> Poll {
    let vms = vms.as_array().unwrap();
    let running: Vec<Value> = vms
        .iter()
        .filter(|v| v["info"]["ended"].is_null())
        .cloned()
        .collect();
    let infos: Vec<Value> = vms.iter().map(|v| v["info"].clone()).collect();
    Poll {
        stats: serde_json::from_value(json!({ "now": now, "node": [], "vms": running })).unwrap(),
        vms: serde_json::from_value(json!(infos)).unwrap(),
    }
}

fn vm(name: &str, ended: Value, history: Value) -> Value {
    json!({
        "info": { "name": name, "vm_address": null, "mem_mib": 256, "vcpus": 1,
                  "started_at": 1000, "ended": ended, "route": null },
        "history": history,
    })
}

fn rates(cpu: f64, mem: u64) -> Value {
    json!({ "cpu_percent": cpu, "memory_bytes": mem, "io_read_per_sec": 0,
            "io_write_per_sec": 0, "rx_per_sec": 0, "tx_per_sec": 0 })
}

#[test]
fn a_running_vm_is_a_box_on_the_node_with_its_latest_rates() {
    let mut cluster = Cluster::default();
    cluster.update(Ok(poll(
        2000,
        json!([vm(
            "web",
            json!(null),
            json!([rates(5.0, 10), rates(42.5, 64 << 20)])
        )]),
    )));

    let boxes = &cluster.node().vms;
    assert_eq!(boxes.len(), 1);
    assert_eq!(boxes[0].name, "web");
    assert_eq!(boxes[0].state, VmState::Running);
    assert_eq!(boxes[0].cpu_percent, Some(42.5));
    assert_eq!(boxes[0].memory_bytes, Some(64 << 20));
    assert_eq!(boxes[0].mem_mib, 256);
}

#[test]
fn a_parked_vm_stays_on_the_node_as_a_parked_box_however_long_ago() {
    let mut cluster = Cluster::default();
    cluster.update(Ok(poll(
        90_000,
        json!([vm(
            "quiz",
            json!({ "at": 2000, "reason": "parked" }),
            json!([])
        )]),
    )));

    let boxes = &cluster.node().vms;
    assert_eq!(boxes.len(), 1);
    assert_eq!(boxes[0].state, VmState::Parked);
    assert_eq!(boxes[0].cpu_percent, None);
}

#[test]
fn an_ended_vm_fades_out_over_ten_seconds_then_drops_off() {
    let mut cluster = Cluster::default();
    cluster.update(Ok(poll(
        2004,
        json!([
            vm("job", json!({ "at": 2000, "reason": "exited" }), json!([])),
            vm("old", json!({ "at": 1990, "reason": "crashed" }), json!([])),
        ]),
    )));

    let boxes = &cluster.node().vms;
    assert_eq!(boxes.len(), 1, "old ended 14 s ago and is gone");
    assert_eq!(boxes[0].name, "job");
    assert_eq!(boxes[0].state, VmState::Ended(EndReason::Exited));
    assert_eq!(boxes[0].opacity, 0.6);
}

#[test]
fn the_node_shows_its_latest_rates_and_goes_grey_while_the_agent_is_unreachable() {
    let mut cluster = Cluster::default();
    let mut up = poll(2000, json!([vm("web", json!(null), json!([]))]));
    up.stats.node = serde_json::from_value(json!([
        { "cpu_percent": 1.0, "memory_used_bytes": 1, "memory_total_bytes": 8,
          "rx_per_sec": 0, "tx_per_sec": 0 },
        { "cpu_percent": 12.5, "memory_used_bytes": 2u64 << 30, "memory_total_bytes": 16u64 << 30,
          "rx_per_sec": 300, "tx_per_sec": 40 },
    ]))
    .unwrap();
    cluster.update(Ok(up));
    assert_eq!(cluster.node().rates.unwrap().cpu_percent, 12.5);
    assert_eq!(cluster.node().unreachable, None);

    cluster.update(Err("connect: no such file".into()));
    assert_eq!(
        cluster.node().unreachable.as_deref(),
        Some("connect: no such file")
    );
    assert_eq!(cluster.node().vms.len(), 1, "the last VMs stay, greyed");

    cluster.update(Ok(poll(2001, json!([]))));
    assert_eq!(cluster.node().unreachable, None);
    assert_eq!(cluster.node().rates, None, "sampling again");
}

#[test]
fn a_running_vm_offers_park_and_shows_parking_until_a_poll_finds_it_parked() {
    let running = || poll(2000, json!([vm("web", json!(null), json!([]))]));
    let mut cluster = Cluster::default();
    cluster.update(Ok(running()));
    assert_eq!(cluster.node().vms[0].command, Some(Command::Park));
    assert_eq!(cluster.node().vms[0].note, None);

    cluster.request("web", Command::Park);
    assert_eq!(cluster.node().vms[0].note.as_deref(), Some("parking…"));
    cluster.answered("web", Ok(()));
    cluster.update(Ok(running()));
    assert_eq!(
        cluster.node().vms[0].note.as_deref(),
        Some("parking…"),
        "not parked yet"
    );

    cluster.update(Ok(poll(
        2001,
        json!([vm(
            "web",
            json!({ "at": 2001, "reason": "parked" }),
            json!([])
        )]),
    )));
    assert_eq!(cluster.node().vms[0].note, None);
    assert_eq!(cluster.node().vms[0].command, Some(Command::Wake));
}

#[test]
fn a_failed_wake_shows_the_agents_error_on_the_box_and_ended_vms_offer_nothing() {
    let mut cluster = Cluster::default();
    cluster.update(Ok(poll(
        2000,
        json!([
            vm("quiz", json!({ "at": 1500, "reason": "parked" }), json!([])),
            vm("job", json!({ "at": 1999, "reason": "exited" }), json!([])),
        ]),
    )));
    assert_eq!(cluster.node().vms[1].command, None);

    cluster.request("quiz", Command::Wake);
    assert_eq!(cluster.node().vms[0].note.as_deref(), Some("waking…"));
    cluster.answered("quiz", Err("no snapshot for quiz".into()));
    assert_eq!(
        cluster.node().vms[0].note.as_deref(),
        Some("no snapshot for quiz")
    );
    assert_eq!(cluster.node().vms[0].state, VmState::Parked);
}

#[test]
fn a_waking_vm_keeps_its_box_while_the_agent_starts_it_and_lists_it_nowhere() {
    let parked = || {
        poll(
            2000,
            json!([vm(
                "quiz",
                json!({ "at": 1500, "reason": "parked" }),
                json!([])
            )]),
        )
    };
    let mut cluster = Cluster::default();
    cluster.update(Ok(parked()));
    cluster.request("quiz", Command::Wake);

    // While the wake runs the agent lists the VM as neither parked nor running.
    cluster.update(Ok(poll(2001, json!([]))));
    assert_eq!(cluster.node().vms.len(), 1);
    assert_eq!(cluster.node().vms[0].note.as_deref(), Some("waking…"));

    cluster.answered("quiz", Ok(()));
    cluster.update(Ok(poll(2002, json!([vm("quiz", json!(null), json!([]))]))));
    assert_eq!(cluster.node().vms[0].state, VmState::Running);
    assert_eq!(cluster.node().vms[0].note, None);

    // Once answered, a VM missing from a poll is gone (someone removed it).
    cluster.request("quiz", Command::Park);
    cluster.answered("quiz", Ok(()));
    cluster.update(Ok(poll(2003, json!([]))));
    assert!(cluster.node().vms.is_empty());
}

#[test]
fn parked_boxes_are_dimmed_and_a_greyed_node_offers_no_commands() {
    let up = || {
        poll(
            2000,
            json!([
                vm("web", json!(null), json!([])),
                vm("quiz", json!({ "at": 1500, "reason": "parked" }), json!([])),
            ]),
        )
    };
    let mut cluster = Cluster::default();
    cluster.update(Ok(up()));
    assert_eq!(cluster.node().vms[0].opacity, 1.0);
    assert_eq!(cluster.node().vms[1].opacity, 0.6);

    cluster.update(Err("connect: refused".into()));
    assert!(cluster.node().vms.iter().all(|vm| vm.command.is_none()));

    cluster.update(Ok(up()));
    assert_eq!(cluster.node().vms[1].command, Some(Command::Wake));
}
