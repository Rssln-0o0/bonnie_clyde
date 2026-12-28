//! The end-of-session summary: one short report per player in the log, so
//! how a session went is clear at a glance.

use coop_net::NetStats;

/// What the summary is made from.
pub struct Input<'a> {
    /// How long the session lasted (s).
    pub secs: f32,
    /// Our own name: not shown, as the log already names us at the start.
    #[allow(dead_code)]
    pub me: &'a str,
    pub partner: &'a str,
    pub hosting: bool,
    pub net: &'a NetStats,
    pub send_errors: u64,
    pub team: &'a crate::team::Counts,
    pub stand_in: &'a crate::partner::Counts,
    /// Each feature's name and [`crate::feature::Feature::describe`].
    pub features: Vec<(&'static str, String)>,
    /// Bug moments marked here and received.
    pub marks: u32,
    /// Warnings and errors logged during the session.
    pub warnings: u64,
    pub errors: u64,
}

/// How the link held up over the session.
///
/// - **good**: average round trip under 80 ms, worst under 250 ms, and
///   under 1 % of the partner's states lost;
/// - **fair**: average under 150 ms, worst under 500 ms, and under 5 % lost;
/// - **poor**: anything worse.
///
/// Without a measured round trip only the loss counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Good,
    Fair,
    Poor,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Good => "good",
            Verdict::Fair => "fair",
            Verdict::Poor => "poor",
        }
    }
}

/// Estimated gaps in state sequence numbers, in percent, or `None`
/// when none were expected.
pub fn lost_percent(net: &NetStats) -> Option<f64> {
    let expected = net.states + net.states_missed;
    (expected > 0).then(|| net.states_missed as f64 * 100.0 / expected as f64)
}

/// See [`Verdict`] for the thresholds.
pub fn verdict(net: &NetStats) -> Verdict {
    let lost = lost_percent(net).unwrap_or(0.0);
    let (avg, worst) = match net.rtt_avg_ms {
        Some(avg) => (avg, net.rtt_max_ms),
        None => (0.0, 0.0),
    };
    if avg < 80.0 && worst < 250.0 && lost < 1.0 {
        Verdict::Good
    } else if avg < 150.0 && worst < 500.0 && lost < 5.0 {
        Verdict::Fair
    } else {
        Verdict::Poor
    }
}

/// A length of time for people: "40 s", "42 min", "1 h 05 min".
pub fn duration(secs: f32) -> String {
    let secs = secs.max(0.0).round() as u64;
    if secs < 60 {
        format!("{secs} s")
    } else if secs < 3600 {
        format!("{} min", (secs + 30) / 60)
    } else {
        let mins = (secs + 30) / 60;
        format!("{} h {:02} min", mins / 60, mins % 60)
    }
}

/// A few lines for the log.
pub fn report(i: &Input) -> Vec<String> {
    let mut out = Vec::new();
    let partner = if i.partner.is_empty() { "your partner" } else { i.partner };
    let role = if i.hosting { "you hosted" } else { "you joined" };
    out.push(format!("session with {partner} ({role}) lasted {}", duration(i.secs)));
    out.push(link_line(i));
    out.push(team_line(i));
    for (name, text) in &i.features {
        if !text.is_empty() {
            out.push(format!("{name}: {text}"));
        }
    }
    out.push(health_line(i));
    out
}

fn link_line(i: &Input) -> String {
    let net = i.net;
    let mut parts = Vec::new();
    match net.rtt_avg_ms {
        Some(avg) => parts.push(format!("round trip {avg:.0} ms on average, {:.0} ms at worst", net.rtt_max_ms)),
        None => parts.push("no round trip measured".to_string()),
    }
    match lost_percent(net) {
        Some(lost) => parts.push(format!("{lost:.1} % state sequence gaps")),
        None => parts.push("no states received".to_string()),
    }
    if i.send_errors > 0 {
        parts.push(format!("{} send errors", i.send_errors));
    }
    format!("link {}: {}", verdict(net).word(), parts.join(", "))
}

fn team_line(i: &Input) -> String {
    let t = i.team;
    let s = i.stand_in;
    let mut line = format!(
        "team: {} downs, revived {}, revives given {}, bled out {}, deaths caught {}; {} rides; car copies made {}",
        t.downs, t.revived, t.revives_given, t.bled_out, t.deaths_caught, s.rides, s.car_spawns
    );
    if s.car_spawn_failures > 0 {
        line.push_str(&format!(", failed {}", s.car_spawn_failures));
    }
    if s.shots != 0 || s.quiet_shots != 0 || s.skipped_shots != 0 || s.reloads != 0 {
        line.push_str(&format!(", weapon replay {} audible, {} quiet, {} skipped, {} reload requests accepted",
            s.shots, s.quiet_shots, s.skipped_shots, s.reloads));
    }
    line
}

fn health_line(i: &Input) -> String {
    let mut line = format!("{} marks, {} warnings, {} errors", i.marks, i.warnings, i.errors);
    if i.warnings > 0 || i.errors > 0 {
        line.push_str("; check the log for: ");
        let mut what = Vec::new();
        if i.errors > 0 {
            what.push("ERROR");
        }
        if i.warnings > 0 {
            what.push("WARN");
        }
        line.push_str(&what.join(", "));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{partner, team};

    fn net(avg: Option<f32>, worst: f32, states: u64, missed: u64) -> NetStats {
        NetStats { rtt_avg_ms: avg, rtt_max_ms: worst, states, states_missed: missed, ..Default::default() }
    }

    fn input<'a>(net: &'a NetStats, team: &'a team::Counts, stand_in: &'a partner::Counts) -> Input<'a> {
        Input {
            secs: 42.0 * 60.0,
            me: "Tom",
            partner: "Ana",
            hosting: true,
            net,
            send_errors: 0,
            team,
            stand_in,
            features: vec![("wheel", "3 picks".to_string()), ("story", String::new())],
            marks: 1,
            warnings: 0,
            errors: 0,
        }
    }

    #[test]
    fn durations_read_well() {
        assert_eq!(duration(40.0), "40 s");
        assert_eq!(duration(42.0 * 60.0), "42 min");
        assert_eq!(duration(3900.0), "1 h 05 min");
        assert_eq!(duration(-3.0), "0 s");
    }

    #[test]
    fn loss_is_missed_over_expected() {
        assert_eq!(lost_percent(&net(None, 0.0, 0, 0)), None);
        let lost = lost_percent(&net(None, 0.0, 95, 5)).unwrap();
        assert!((lost - 5.0).abs() < 1e-9);
    }

    #[test]
    fn verdict_follows_the_thresholds() {
        assert_eq!(verdict(&net(Some(40.0), 120.0, 1000, 2)), Verdict::Good);
        assert_eq!(verdict(&net(Some(100.0), 120.0, 1000, 2)), Verdict::Fair);
        assert_eq!(verdict(&net(Some(40.0), 300.0, 1000, 2)), Verdict::Fair);
        assert_eq!(verdict(&net(Some(40.0), 120.0, 970, 30)), Verdict::Fair);
        assert_eq!(verdict(&net(Some(200.0), 120.0, 1000, 0)), Verdict::Poor);
        assert_eq!(verdict(&net(Some(40.0), 120.0, 900, 100)), Verdict::Poor);
        // No round trip yet: only the loss counts.
        assert_eq!(verdict(&net(None, 0.0, 0, 0)), Verdict::Good);
    }

    #[test]
    fn report_reads_as_a_summary() {
        let n = net(Some(35.4), 180.0, 990, 10);
        let t = team::Counts { downs: 2, revived: 1, revives_given: 3, bled_out: 1, deaths_caught: 1, ..Default::default() };
        let s = partner::Counts { rides: 4, car_spawns: 6, car_spawn_failures: 1, ..Default::default() };
        let lines = report(&input(&n, &t, &s));
        assert_eq!(lines[0], "session with Ana (you hosted) lasted 42 min");
        assert_eq!(lines[1], "link fair: round trip 35 ms on average, 180 ms at worst, 1.0 % state sequence gaps");
        assert_eq!(
            lines[2],
            "team: 2 downs, revived 1, revives given 3, bled out 1, deaths caught 1; 4 rides; car copies made 6, failed 1"
        );
        assert_eq!(lines[3], "wheel: 3 picks");
        assert_eq!(lines[4], "1 marks, 0 warnings, 0 errors");
        assert_eq!(lines.len(), 5, "empty descriptions are left out");
    }

    #[test]
    fn report_points_at_problems() {
        let n = net(None, 0.0, 0, 0);
        let t = team::Counts::default();
        let s = partner::Counts::default();
        let mut i = input(&n, &t, &s);
        i.partner = "";
        i.hosting = false;
        i.send_errors = 2;
        i.warnings = 3;
        i.errors = 1;
        let lines = report(&i);
        assert_eq!(lines[0], "session with your partner (you joined) lasted 42 min");
        assert_eq!(lines[1], "link good: no round trip measured, no states received, 2 send errors");
        assert_eq!(lines.last().unwrap(), "1 marks, 3 warnings, 1 errors; check the log for: ERROR, WARN");
    }
}
