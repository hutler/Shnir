use super::*;
use std::collections::{BTreeMap, BTreeSet};

const MIN: usize = 5;
#[derive(Default)]
struct Group {
    sessions: BTreeSet<String>,
    crashes: usize,
    hangs: usize,
    counters: [u64; 17],
    windows: u64,
    measured: BTreeSet<String>,
    ram: BTreeMap<String, u64>,
    vram: BTreeMap<String, u64>,
}

fn peak(values: &BTreeMap<String, u64>) -> Option<u64> {
    if values.len() < MIN {
        return None;
    }
    values.values().max().copied()
}

impl App {
    pub(super) async fn hardware_groups(&self, p: &str, v: &V) -> Result<V> {
        let from = releases::date(v, "from")?;
        let to = releases::date(v, "to")?;
        if from.is_some() && to.is_some() && from >= to {
            return Err(BAD);
        }
        for field in ["map", "gpu", "driver"] {
            if let Some(value) = v[field].as_str()
                && shnir_core::game_value(field, value) != Some(value)
            {
                return Err(BAD);
            }
        }
        // Pick the first start before filtering. The result is a launch-level association,
        // not an attribution of a crash to a particular frame or hardware device.
        let rows=q(r#"WITH scoped AS (
          SELECT id,occurred,json_extract(payload,'$.session_id') sid,
          json_extract(payload,'$.kind') kind,json_extract(payload,'$.build_id') build,
          json_extract(payload,'$.environment') env,json_extract(payload,'$.channel') channel,
          json_extract(payload,'$.game') game,json_extract(payload,'$.performance') perf
          FROM events WHERE project=?1 AND trust=?2 AND payload IS NOT NULL AND json_valid(payload)
          AND json_extract(payload,'$.kind') IN ('session_start','performance','crash','hang')
        ), ranked AS (
          SELECT *,row_number() OVER (PARTITION BY sid ORDER BY occurred,id) rn FROM scoped WHERE kind='session_start'
        ), launches AS (
          SELECT * FROM ranked WHERE rn=1 AND build=?3 AND env=?4 AND channel=?5
          AND (?6 IS NULL OR occurred>=?6) AND (?7 IS NULL OR occurred<?7)
        ), activity AS (
          SELECT e.* FROM scoped e JOIN launches l ON l.sid=e.sid AND e.build=l.build AND e.env=l.env
          WHERE e.kind IN ('crash','hang','performance') AND (e.channel=l.channel OR e.channel IS NULL)
          AND e.occurred>=l.occurred
        ), outcomes AS (
          SELECT sid,max(kind='crash') crashed,max(kind='hang') hung FROM activity GROUP BY sid
        ), windows AS (
          SELECT *,row_number() OVER (PARTITION BY sid,json_extract(perf,'$.index') ORDER BY occurred,id) rn
          FROM activity WHERE kind='performance' AND json_extract(perf,'$.origin')=?8
        )
        SELECT w.sid,w.game,w.perf,o.crashed,o.hung FROM windows w JOIN outcomes o USING(sid)
        WHERE w.rn=1 AND w.game IS NOT NULL LIMIT 50001"#)
            .bind(p).bind(req(v,"source")?).bind(req(v,"build_id")?).bind(req(v,"environment")?)
            .bind(req(v,"channel")?).bind(from).bind(to).bind(req(v,"origin")?).fetch_all(self.db()).await?;
        if rows.len() > 50_000 {
            return Err(Fault(413, "narrow_time_range"));
        }
        let mut groups = BTreeMap::<String, Group>::new();
        for row in rows {
            let key = row.get::<&str, _>("game");
            let labels: V = serde_json::from_str(key).map_err(|_| BAD)?;
            if ["map", "gpu", "driver"]
                .iter()
                .any(|k| v.get(*k).is_some() && labels[*k] != v[*k])
            {
                continue;
            }
            let sid = row.get::<&str, _>("sid");
            let w: V = serde_json::from_str(row.get("perf")).map_err(|_| BAD)?;
            let bins: [u64; 17] = serde_json::from_value(w["bins"].clone()).map_err(|_| BAD)?;
            let group = groups.entry(key.to_owned()).or_default();
            if group.sessions.insert(sid.to_owned()) {
                group.crashes += usize::from(row.get::<bool, _>("crashed"));
                group.hangs += usize::from(row.get::<bool, _>("hung"));
            }
            group.windows += 1;
            if bins.iter().any(|b| *b > 0) {
                group.measured.insert(sid.to_owned());
            }
            for (counter, n) in group.counters.iter_mut().zip(bins) {
                *counter += n;
            }
            for (field, values) in [
                ("peak_ram_mib", &mut group.ram),
                ("peak_vram_mib", &mut group.vram),
            ] {
                if let Some(n) = w[field].as_u64() {
                    let current = values.entry(sid.to_owned()).or_default();
                    *current = (*current).max(n);
                }
            }
        }
        let mut items = Vec::new();
        for (key, g) in groups {
            let n = g.sessions.len();
            if n < MIN {
                continue;
            }
            let game: V = serde_json::from_str(&key).map_err(|_| BAD)?;
            let timings = (g.measured.len() >= MIN).then(|| shnir_core::frame_summary(&g.counters));
            items.push(json!({"game":game,"measured_launches":n,"crashed":g.crashes,"hung":g.hangs,
                "crash_percent":100.0*g.crashes as f64/n as f64,"hang_percent":100.0*g.hangs as f64/n as f64,
                "duration_ms":g.windows*10000,"frame_summary":timings,"peak_ram_mib":peak(&g.ram),"peak_vram_mib":peak(&g.vram)}));
            if items.len() > 50 {
                break;
            }
        }
        let truncated = items.len() > 50;
        items.truncate(50);
        let cohort = json!({"project_id":p,"build_id":v["build_id"],"environment":v["environment"],
            "channel":v["channel"],"origin":v["origin"],"source":v["source"],"from":v["from"],"to":v["to"]});
        Ok(json!({"items":items,"truncated":truncated,"minimum":MIN,
            "cohort":cohort,"interpretation":"association_only"}))
    }
}
