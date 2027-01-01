//! Shared menu, persistence and native boundary with a deterministic script host.
use super::*;
use crate::{settings::Settings, world};
use larp_mod_api::{Api, Guid, natives as n};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
static CALLS: AtomicUsize = AtomicUsize::new(0);
static CREATED: AtomicUsize = AtomicUsize::new(0);
static DELETED: AtomicUsize = AtomicUsize::new(0);
static MODE: AtomicUsize = AtomicUsize::new(0);
extern "C" fn present(_: u64) -> bool {
    true
}
extern "C" fn native(hash: u64, _: *const u64, _: u32, out: *mut u64) -> bool {
    CALLS.fetch_add(1, Relaxed);
    let mode = MODE.load(Relaxed);
    let value = match hash {
        n::PLAYER_PED_ID => {
            if mode == 1 {
                0
            } else {
                17
            }
        }
        n::GET_ENTITY_MODEL => 9,
        n::IS_ENTITY_A_VEHICLE | n::IS_ENTITY_A_PED => match mode {
            6 => 0,
            7 => return false,
            _ => 1,
        },
        n::IS_MODEL_VALID
        | n::IS_SCREEN_FADED_IN
        | n::IS_GAMEPLAY_CAM_RENDERING
        | n::DOES_ENTITY_EXIST => 1,
        n::HAS_MODEL_LOADED => u64::from(mode != 2),
        n::IS_PED_IN_ANY_VEHICLE => u64::from(mode == 3 || mode == 4),
        n::GET_VEHICLE_PED_IS_USING => 20,
        n::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS => 3,
        n::GET_PED_IN_VEHICLE_SEAT => match mode {
            3 => 19,
            4 => 17,
            5 => return false,
            _ => 0,
        },
        n::CREATE_PED | n::CREATE_VEHICLE => {
            CREATED.fetch_add(1, Relaxed);
            0
        }
        n::DELETE_PED | n::DELETE_VEHICLE => {
            DELETED.fetch_add(1, Relaxed);
            0
        }
        _ => 0,
    };
    unsafe {
        out.write(value);
    }
    true
}
static MOCK: Api = Api {
    native_exists: present,
    invoke: native,
    ..api::API
};
#[test]
fn script_lifecycle_storage_and_idle() {
    let _guard = crate::TEST_LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(unified)]
    SELECTED.store(true, std::sync::atomic::Ordering::Release);
    let dir = std::env::temp_dir().join(format!(
        "bc-w1-{}-{}",
        std::process::id(),
        crate::debug::unix_ms()
    ));
    std::fs::create_dir(&dir).unwrap();
    *lock(&DIRECTORY) = Some(CString::new(dir.to_str().unwrap()).unwrap());
    let m = Mod::new(&MOCK, "bc_coop").unwrap();
    let mut settings = Settings::load(&m);
    settings.name = "PrivateTester".into();
    settings.code = "PrivateCode".into();
    assert!(settings.save(&m));
    assert_eq!(Settings::load(&m).name, "PrivateTester");
    assert!(dir.join("settings.txt").is_file());
    let mut game = Game {
        menu: crate::initialize(&m),
        m: m.clone(),
        typing: None,
    };
    let before = CALLS.load(Relaxed);
    for _ in 0..300 {
        crate::tick(&m, &mut game.menu, &mut game.typing);
    }
    assert_eq!(CALLS.load(Relaxed), before);
    game.menu.set_open(&m, true);
    crate::tick(&m, &mut game.menu, &mut game.typing);
    assert!(game.menu.is_open());
    game.release();
    assert!(!game.menu.is_open());
    let report = crate::report::snapshot_report(crate::coop().as_ref().unwrap());
    assert!(
        !report.contains("PrivateCode")
            && !report.contains("PrivateTester")
            && !report.contains(dir.to_str().unwrap())
    );
    assert!(
        crate::run(
            &m,
            crate::Action::Host {
                port: None,
                code: None
            }
        )
        .is_err()
    );
    assert!(crate::coop().as_ref().unwrap().session.is_none());
    for mode in [1, 2, 3] {
        MODE.store(mode, Relaxed);
        assert!(gate::check_world(&m).is_err());
    }
    let me = Guid { low: 17, high: 0 };
    let car = Guid { low: 20, high: 0 };
    MODE.store(4, Relaxed);
    assert!(gate::check_world(&m).is_ok());
    assert!(!gate::seat_free(&m, car, -1));
    world::delete(&m, me, false);
    world::delete(&m, car, true);
    MODE.store(5, Relaxed);
    assert!(!gate::seat_free(&m, car, -1));
    world::delete(&m, car, true);
    assert_eq!(DELETED.load(Relaxed), 0);
    for mode in [6, 7] {
        MODE.store(mode, Relaxed);
        assert!(gate::check_world(&m).is_err());
        assert!(!gate::seat_free(&m, car, -1));
        world::delete(&m, car, true);
        world::delete(&m, car, false);
    }
    assert_eq!(DELETED.load(Relaxed), 0);
    MODE.store(2, Relaxed);
    let at = Vector3::new(1., 2., 3.);
    assert!(matches!(
        world::request_ped(&m, 9, at, 0.),
        world::Spawned::Refused
    ));
    assert_eq!(CREATED.load(Relaxed), 0);
    MODE.store(0, Relaxed);
    assert!(gate::check_world(&m).is_ok());
    assert!(gate::seat_free(&m, car, -1));
    assert!(!gate::seat_free(&m, car, 3));
    assert!(matches!(
        world::request_ped(&m, 9, at, 0.),
        world::Spawned::Queued
    ));
    assert!(matches!(
        world::request_vehicle(&m, 9, at, 0.),
        world::Spawned::Queued
    ));
    world::delete(&m, car, true);
    assert_eq!(CREATED.load(Relaxed), 2);
    assert_eq!(DELETED.load(Relaxed), 1);
    debug::close("test");
    check_report_files(&m, &dir);
    crate::coop().take();
    *lock(&DIRECTORY) = None;
    #[cfg(unified)]
    SELECTED.store(false, std::sync::atomic::Ordering::Release);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn invalid_headers_refused_before_startup() {
    let mut callbacks = ModCallbacks::default();
    unsafe {
        assert!(!pengvin_mod_entry(std::ptr::null(), &mut callbacks));
        let mut table = std::mem::MaybeUninit::<HostApi>::zeroed();
        let ptr = table.as_mut_ptr();
        (*ptr).abi_version = 1;
        (*ptr).size = 8;
        assert!(!pengvin_mod_entry(ptr, &mut callbacks));
        (*ptr).size = size_of::<HostApi>() as u32;
        assert!(!pengvin_mod_entry(ptr, &mut callbacks));
        assert!(callbacks.tick.is_none());
    }
}

#[test]
fn optional_failure_only_removes_dependent_channels() {
    use crate::roam::*;
    let lookup = |key: &str| {
        registry::OPTIONAL
            .iter()
            .flat_map(|(_, list)| list.iter())
            .find(|v| v.key == key)
            .map(|v| v.hash)
    };
    let all = crate::feature::Features::default().offer_with_style(false);
    for (id, removed) in [
        (n::IS_DOOR_CLOSED, DOORS),
        (n::GET_PED_NEARBY_PEDS, STREET | COMBAT),
        (n::_GET_OBJECT_FROM_INDEXED_ITEM, DOORS | PROPS | SITES),
        (n::HAS_OBJECT_BEEN_BROKEN, PROPS | SITES),
        (n::IS_PED_SHOOTING, WEAPONS),
        (world::SET_PLAYER_WANTED_LEVEL, POLICE),
    ] {
        let mut faults = vec![];
        let disabled = registry::optional_gaps(lookup, |h| h != id, |v, _| faults.push(v.hash));
        assert_eq!(faults, [id]);
        assert_eq!(Roam::default().offer(all & !disabled), all & !removed);
    }
    assert_eq!(
        registry::optional_gaps(lookup, |_| true, |_, _| panic!()),
        0
    );
}

#[test]
fn cross_loader_profiles_negotiate_both_host_directions_over_udp() {
    use crate::roam::*;
    use coop_net::{Compatibility, Me, PlayerState, Role, Session, Status, Timing, Vehicle};
    use std::time::Duration;
    #[track_caller]
    fn wait(ok: impl Fn() -> bool) {
        let start = Instant::now();
        while !ok() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let wing = compatibility();
    let asi = Compatibility {
        runtime: Some((1, 1)),
        outfits: true,
        parts: true,
        plates: true,
        ..Default::default()
    };
    let features = crate::feature::Features::default();
    let me = |role: Role| Me {
        role: Some(role),
        name: role.name().into(),
        code: String::new(),
        version: "W2".into(),
    };
    let standalone = Compatibility {
        vodka_build: Some(1794606036),
        ..Default::default()
    };
    let larp = Compatibility::default();
    let garage = |caps| Compatibility { parts: true, plates: true, ..caps };
    for (a, b) in [
        (Compatibility { outfits:true, ..wing }, asi),
        (Compatibility { outfits:true, ..standalone }, Compatibility { outfits:true, ..wing }),
        (Compatibility { outfits:true, ..wing }, Compatibility { outfits:true, ..larp }),
        (garage(wing), garage(standalone)),
        (garage(larp), asi),
    ].into_iter().chain({
        // Exercise all 16 directed loader profiles as well as the special
        // partial-capability pairs above. This does not execute a real loader.
        let profiles = [wing, standalone, larp, asi];
        profiles.into_iter().flat_map(move |host| profiles.map(|guest| (host, guest)))
    }) {
        let host = Session::host_with(0, me(Role::Jason), Timing::default()).unwrap();
        let guest = Session::join_with(
            ([127, 0, 0, 1], host.port()).into(),
            me(Role::Lucia),
            Timing::default(),
        )
        .unwrap();
        wait(|| {
            host.view().status == Status::Connected && guest.view().status == Status::Connected
        });
        host.set_compatibility(a);
        guest.set_compatibility(b);
        wait(|| {
            host.view().partner.and_then(|v| v.compatibility) == Some(b)
                && guest.view().partner.and_then(|v| v.compatibility) == Some(a)
        });
        let state = |caps: Compatibility, seat| PlayerState {
            roam: Roam::default().offer(features.offer_with_style(caps.outfits || caps.parts)) | REPLICA_PRESENT,
            vehicle: Some(Vehicle {
                instance: 7,
                model: 9,
                plate: (a.plates && b.plates && seat == -1).then(|| "BC  0123".to_owned()),
                seat,
                doors: 1,
                engine: true,
                ..Default::default()
            }),
            weapon: 42,
            suppressed: true,
            wanted: 2,
            ..Default::default()
        };
        let driver = state(a, -1);
        let passenger = state(b, 0);
        for (tx, rx, local, remote) in [
            (&host, &guest, &passenger, &driver),
            (&guest, &host, &driver, &passenger),
        ] {
            let seq = tx.send_state(remote).unwrap();
            wait(|| rx.view().partner.is_some_and(|p| p.state_seq == Some(seq)));
            let p = rx.view().partner.unwrap();
            assert_eq!(p.state.as_ref(), Some(remote));
            let mut roam = Roam::default();
            roam.update(Some(local), p.state.as_ref(), p.state_age);
            assert_eq!(roam.allows(APPEARANCE), (a.outfits || a.parts) && (b.outfits || b.parts));
            if a.parts && b.parts {
                let items = [11u32, 17].map(u32::to_le_bytes).concat();
                assert!(tx.send_style(9, Some(7), &items));
                wait(|| rx.events().into_iter().any(|e| matches!(e,
                    coop_net::Event::Style { model: 9, vehicle: Some(7), bytes, .. } if bytes == items
                )));
            }
            if a.outfits && b.outfits {
                let key = [42,0,0,0,4,1,2,3,0,0,15,255];
                assert!(tx.send_style(crate::world::JASON, None, &key));
                wait(|| rx.events().into_iter().any(|e| matches!(e,
                    coop_net::Event::Style { model: crate::world::JASON, vehicle: None, bytes, .. } if bytes == key
                )));
            }
            for bit in [
                PLAYER, CARS, WEAPONS, POLICE, PROPS, SITES, DOORS, STREET, COMBAT,
            ] {
                assert!(roam.allows(bit));
            }
        }
    }
}

// Use the same deterministic script host and its private data directory.
// Exercise the real manual export action both before and after losing a peer.
fn check_report_files(m: &Mod, dir: &std::path::Path) {
    use coop_net::{Me, Role, Session, Status, Timing};
    use std::time::{Duration, Instant};
    let me = |role, code: &str| Me {
        name: "PrivateTester".into(),
        role: Some(role),
        code: code.into(),
        version: "PrivateVersion".into(),
    };
    let mut host = Session::host(0, me(Role::Jason, "PrivateCode")).unwrap();
    let addr = ([127, 0, 0, 1], host.port()).into();
    let timing = Timing {
        give_up: Duration::from_millis(450),
        ..Timing::default()
    };
    let inspect = |expected: &str, index: usize| {
        crate::run(m, crate::Action::SafeReport).unwrap();
        let suffix = if index == 0 {
            String::new()
        } else {
            format!("_{index:03}")
        };
        let path = dir
            .join("logs")
            .join(format!("bc_coop_diagnostics{suffix}.txt"));
        let data = std::fs::read_to_string(path).unwrap();
        assert!(data.contains("schema=3\n") && data.contains(&format!("connection={expected}\n")));
        let role = if index == 2 { "host" } else { "guest" };
        assert!(data.contains(&format!("role={role}\n")));
        let mut keys = std::collections::HashSet::new();
        for line in data.lines().skip(1) {
            assert!(
                keys.insert(line.split_once('=').unwrap().0),
                "duplicate field"
            );
        }
        for canary in [
            "PrivateTester",
            "PrivateVersion",
            "PrivateCode",
            "DeniedCode",
            "PrivateCrash",
            "127.0.0.1",
            dir.to_str().unwrap(),
            env!("COOP_BUILD_UNIX"),
        ] {
            assert!(!data.contains(canary));
        }
    };
    for (index, code) in ["DeniedCode", "PrivateCode"].into_iter().enumerate() {
        let guest = Session::join_with(addr, me(Role::Lucia, code), timing).unwrap();
        let limit = Instant::now() + Duration::from_secs(3);
        while guest.view().status == Status::Connecting {
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut guard = crate::coop();
        let c = guard.as_mut().unwrap();
        c.last_disconnect = Some("PrivateCrash C:\\Users\\PrivateTester".into());
        c.session = Some(guest);
        drop(guard);
        if index == 0 {
            inspect("refused", 0);
        } else {
            inspect("connected", 1);
            let mut guard = crate::coop();
            let c = guard.as_mut().unwrap();
            std::mem::swap(&mut host, c.session.as_mut().unwrap());
            drop(guard);
            inspect("connected", 2);
            let mut guard = crate::coop();
            let c = guard.as_mut().unwrap();
            std::mem::swap(&mut host, c.session.as_mut().unwrap());
            crate::end_session(m, c, "PrivateCrash");
            drop(guard);
            inspect("connected", 3);
        }
    }
    drop(host);
    let cached = crate::coop()
        .as_ref()
        .unwrap()
        .last_safe_report
        .clone()
        .unwrap();
    assert!(cached.contains("role=guest"));
    // A bound but silent socket makes timeout deterministic without ICMP errors.
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let guest = Session::join_with(
        silent.local_addr().unwrap(),
        me(Role::Lucia, "PrivateCode"),
        timing,
    )
    .unwrap();
    let limit = Instant::now() + Duration::from_secs(3);
    while guest.view().status == Status::Connecting {
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(5));
    }
    crate::coop().as_mut().unwrap().session = Some(guest);
    inspect("join_timeout", 4);
}
