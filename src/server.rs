//! The tools: what an agent can read and change, on top of `fmlibre_core::Session`.
//!
//! Every write goes through the core's own checks (the build is one the editor knows or editing it was allowed, the
//! object still belongs to the same person, the value fits the field, the old value looks like that field's, and it
//! reads back as written). Each write is logged in memory for `fm_undo`.

use std::time::{SystemTime, UNIX_EPOCH};

use fmlibre_core::{
    ATTRIBUTE_GROUPS, ArraySource, AttributeBound, Change, ClubFilter, ClubIndex, Entity, Field, Healed, Kind, Lifted,
    LoanDetails, NOT_FOR_SALE, NameChange, NameKind, Nation, PERSONALITY, PlayerFilter, PlayerIndex, PlayerOrder,
    PlayerSummary, RetirementSet, STAFF_ATTRIBUTE_GROUPS, Scale, Session, StaffFilter, StaffIndex, StaffOrder, Target,
    Tie, find_game, fold, job_name, nations, sort_players, sort_staff,
};
use fmlibre_mem::Process;

use crate::names::{clause_name, concern_kind_name, contract_type_name, squad_status_name};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

/// Most rows a search returns, and most people one fm_set_values call writes to.
const MOST_ROWS: usize = 500;
const MOST_TARGETS: usize = 1000;

pub struct Server {
    conn: Option<Conn>,
    /// The default: the game is opened for reading only, and every tool that writes refuses. Writes are turned on with
    /// --allow-writes or FMLIBRE_MCP_ALLOW_WRITES=1.
    read_only: bool,
}

/// The connected game, the lists read from it, and the changes written through this server.
struct Conn {
    session: Session,
    players: PlayerIndex,
    staff: StaffIndex,
    clubs: ClubIndex,
    log: Vec<Entry>,
}

/// One change written through this server.
struct Entry {
    id: usize,
    at_ms: u64,
    entity: Entity,
    uid: u32,
    name: String,
    what: String,
    from: Value,
    to: Value,
    undo: Undo,
    undone: bool,
}

/// What taking a change back takes.
enum Undo {
    Field { target: Target, change: Change },
    Heal(Healed),
    Lift(Lifted),
    Retirement(RetirementSet),
    Name(NameChange),
}

type Res<T> = Result<T, String>;

/// How the user turns edits on, for the agent to pass on: in the Claude Desktop extension's settings, or in any
/// other app's MCP config.
const HOW_TO_ALLOW_EDITS: &str = "To allow edits, the user turns on Allow edits in the Claude Desktop extension's \
                                  settings (Settings > Extensions > FM27 live editor), or adds --allow-writes to the \
                                  server's args in their AI app's MCP config, then restarts the server.";

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn args<T: DeserializeOwned>(value: Value) -> Res<T> {
    serde_json::from_value(value).map_err(|e| format!("Invalid arguments: {e}"))
}

impl Server {
    pub fn new(read_only: bool) -> Self {
        Self { conn: None, read_only }
    }

    pub fn call(&mut self, name: &str, a: Value) -> Res<Value> {
        // A misspelt parameter would otherwise be dropped without a word, and a filter quietly not applied.
        check_parameters(name, &a)?;
        // Connect on first use, so that an agent can go straight to a search. fm_status tries too, but reports a
        // failure as its answer (the game not running, no save loaded) rather than as an error.
        if self.conn.is_none() {
            match name {
                "fm_connect" => {}
                "fm_status" => {
                    if let Err(e) = self.connect() {
                        return Ok(json!({ "connected": false, "error": e,
                            "hint": "Start FM27, load a save, then call fm_connect." }));
                    }
                }
                _ => self.connect()?,
            }
        }
        match name {
            "fm_connect" => {
                self.connect()?;
                self.status()
            }
            "fm_status" => self.status(),
            "fm_reload" => self.reload(),
            "fm_allow_unknown_build" => {
                self.refuse_read_only()?;
                self.conn()?.session.allow_unknown_build();
                self.status()
            }
            "fm_search_players" => self.search_players(args(a)?),
            "fm_search_staff" => self.search_staff(args(a)?),
            "fm_search_clubs" => self.search_clubs(args(a)?),
            "fm_get_player" => self.get_player(args(a)?),
            "fm_get_staff" => self.get_staff(args(a)?),
            "fm_get_club" => self.get_club(args::<Uid>(a)?.uid),
            "fm_list_nations" => self.list_nations(args(a)?),
            "fm_list_fields" => self.list_fields(args(a)?),
            "fm_read_values" => self.read_values(args(a)?),
            "fm_set_values" => self.set_values(args(a)?),
            "fm_extend_contract" => self.extend_contract(args(a)?),
            "fm_heal_player" => self.heal(args::<Uid>(a)?.uid),
            "fm_lift_bans" => self.lift_bans(args::<Uid>(a)?.uid),
            "fm_prevent_retirement" => self.prevent_retirement(args::<Uid>(a)?.uid),
            "fm_get_names" => self.get_names(args(a)?),
            "fm_rename" => self.rename(args(a)?),
            "fm_change_log" => self.change_log(),
            "fm_undo" => self.undo(args::<UndoArgs>(a)?.id),
            _ => Err(format!("Unknown tool: {name}")),
        }
    }

    fn conn(&self) -> Res<&Conn> {
        self.conn.as_ref().ok_or_else(|| "Not connected to the game: call fm_connect.".to_owned())
    }

    fn conn_mut(&mut self) -> Res<&mut Conn> {
        self.conn.as_mut().ok_or_else(|| "Not connected to the game: call fm_connect.".to_owned())
    }

    fn refuse_read_only(&self) -> Res<()> {
        if self.read_only {
            return Err(format!("Writes are off, so nothing was written. {HOW_TO_ALLOW_EDITS}"));
        }
        Ok(())
    }

    /// The connection for a write: refused while read-only, or once the game has loaded another save.
    fn writer(&mut self) -> Res<&mut Conn> {
        self.refuse_read_only()?;
        let conn = self.conn_mut()?;
        if conn.session.save_changed() {
            return Err("The game has loaded a save (or gone back to its menu) since the data was read. \
                        Call fm_reload first; nothing was written."
                .into());
        }
        Ok(conn)
    }

    // ---------------------------------------------------------------- connection

    fn connect(&mut self) -> Res<()> {
        let pid = find_game(None).map_err(err)?;
        let process = if self.read_only {
            Process::open_read(pid).map_err(err)?
        } else {
            Process::open_read_write(pid).or_else(|_| Process::open_read(pid)).map_err(err)?
        };
        let session = Session::connect(process, ArraySource::ProfileFirst).map_err(err)?;
        self.conn = Some(Conn::load(session, Vec::new())?);
        Ok(())
    }

    fn reload(&mut self) -> Res<Value> {
        let Some(Conn { mut session, log, .. }) = self.conn.take() else {
            self.connect()?;
            return self.status();
        };
        session.find_missing_arrays();
        // Undo entries point at objects of the save they were written to: only keep them if it is still loaded.
        let same_save = !session.save_changed();
        let log = if same_save { log } else { Vec::new() };
        match Conn::load(session, log) {
            Ok(conn) => self.conn = Some(conn),
            Err(e) => return Err(format!("Reading the game again failed ({e}); call fm_connect.")),
        }
        self.status()
    }

    fn status(&self) -> Res<Value> {
        let Some(conn) = &self.conn else {
            return Ok(json!({ "connected": false, "hint": "Start FM27, load a save, then call fm_connect." }));
        };
        let s = &conn.session;
        let health = s.health();
        let failed: Vec<String> = health.failed().into_iter().map(|c| c.to_string()).collect();
        let can_write = s.process.can_write();
        Ok(json!({
            "connected": true,
            "game": s.game,
            "buildProfile": s.profile.as_ref().map(|p| p.name.clone()),
            "knownBuild": s.known_build(),
            "gameDate": s.game_date(),
            "players": conn.players.len(),
            "staff": conn.staff.len(),
            "clubs": conn.clubs.len(),
            "humanManagers": conn.staff.iter().filter(|m| m.is_human)
                .map(|m| json!({ "uid": m.uid, "name": m.name, "club": m.club, "clubUid": m.club_uid }))
                .collect::<Vec<_>>(),
            "readOnlyMode": self.read_only,
            "processWritable": can_write,
            "editable": !self.read_only && can_write && s.writes_allowed() && !s.save_changed(),
            "saveChangedSinceRead": s.save_changed(),
            "failedChecks": failed,
            "notes": status_notes(self.read_only, can_write, s),
        }))
    }

    // ---------------------------------------------------------------- reading

    fn search_players(&self, a: SearchArgs<PlayerFilterArgs, PlayerOrderArgs>) -> Res<Value> {
        let conn = self.conn()?;
        let mut filter = a.filter.unwrap_or_default();
        let personality = take_personality(&mut filter.core.attributes, ATTRIBUTE_GROUPS, "players")?;
        // With second nationalities, the nation is matched here, after the core's filter: it reads only main ones.
        let any_nation = if filter.include_second_nationalities { filter.core.nation.take() } else { None };
        let by_value = filter.min_transfer_value.is_some() || filter.max_transfer_value.is_some();
        if filter.core.made_by_game.is_some() && !conn.players.iter().any(|p| p.made_by_game.is_some()) {
            return Err(
                "madeByGame needs the game's newgen mark, which FMLibreEditor cannot read on this game build.".into()
            );
        }
        if filter.owned_by_club_uid.is_some() && !conn.session.loans_known() {
            return Err("ownedByClubUid needs the game's loans, which FMLibreEditor cannot read on this game build. \
                        Use clubUid, which finds the players at a club now, loanees included."
                .into());
        }
        let hits: Vec<_> = conn
            .players
            .search(&a.query)
            .into_iter()
            .filter(|p| filter.core.matches(p))
            .filter(|p| {
                // A price bound only keeps players the game names a price for: not those not for sale.
                !by_value
                    || transfer_value(p).is_some_and(|value| {
                        filter.min_transfer_value.is_none_or(|min| i64::from(value) >= min)
                            && filter.max_transfer_value.is_none_or(|max| i64::from(value) <= max)
                    })
            })
            .collect();
        let hits = conn.keep_personality(hits, Entity::Player, &personality, |p| p.target())?;
        let hits = match any_nation.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(nation) => conn.keep_nationality(hits, nation),
            None => hits,
        };
        let mut hits = match filter.owned_by_club_uid {
            Some(club) => hits.into_iter().filter(|p| conn.owner(p) == Some(club)).collect(),
            None => hits,
        };
        if let Some(order) = a.order {
            if order.by.as_deref() == Some("transferValue") {
                sort_by_value(&mut hits, |p| transfer_value(p).map(i64::from), order.ascending);
            } else {
                let order: PlayerOrder =
                    serde_json::from_value(json!({ "by": order.by, "ascending": order.ascending }))
                        .map_err(|e| format!("Invalid order: {e}"))?;
                sort_players(&mut hits, order);
            }
        }
        Ok(page(&hits, a.limit, a.offset, |p| conn.player_row(p)))
    }

    fn search_staff(&self, a: SearchArgs<StaffFilter, StaffOrder>) -> Res<Value> {
        let conn = self.conn()?;
        let mut filter = a.filter.unwrap_or_default();
        let personality = take_personality(&mut filter.attributes, STAFF_ATTRIBUTE_GROUPS, "staff")?;
        let hits: Vec<_> = conn.staff.search(&a.query).into_iter().filter(|s| filter.matches(s)).collect();
        let mut hits = conn.keep_personality(hits, Entity::Staff, &personality, |s| s.target())?;
        if let Some(order) = a.order {
            sort_staff(&mut hits, order);
        }
        Ok(page(&hits, a.limit, a.offset, |s| json!(s)))
    }

    fn search_clubs(&self, a: SearchArgs<ClubFilter, ()>) -> Res<Value> {
        let conn = self.conn()?;
        let filter = a.filter.unwrap_or_default();
        let hits: Vec<_> = conn.clubs.search(&a.query).into_iter().filter(|c| filter.matches(c)).collect();
        Ok(page(&hits, a.limit, a.offset, |c| json!(c)))
    }

    /// A player's profile, in one object: the core's details (which hold his summary), with what a search row adds.
    fn get_player(&self, a: ProfileArgs) -> Res<Value> {
        let conn = self.conn()?;
        let player = conn.players.get(a.uid).ok_or_else(|| not_found(Entity::Player, a.uid))?;
        let details = conn.session.player_details(player).map_err(err)?.ok_or_else(data_changed)?;
        let mut profile = json!(details);
        name_player_codes(&mut profile);
        name_transfer_value(&mut profile, player.transfer_value);
        // The details' own loan is fuller than a row's, so only the second nationalities come from there.
        profile["secondNations"] = json!(conn.second_nations(player));
        let goalkeeper = player.positions.contains(&"gk");
        shorten_attributes(&mut profile, a.raw, if goalkeeper { &[] } else { goalkeeping_attributes() });
        Ok(profile)
    }

    fn get_staff(&self, a: ProfileArgs) -> Res<Value> {
        let conn = self.conn()?;
        let member = conn.staff.get(a.uid).ok_or_else(|| not_found(Entity::Staff, a.uid))?;
        let details = conn.session.staff_details(member).map_err(err)?.ok_or_else(data_changed)?;
        let mut profile = json!(details);
        if let Some(job) = profile["contract"]["job"].as_u64() {
            profile["contract"]["jobName"] = json!(u8::try_from(job).ok().and_then(job_name));
        }
        shorten_attributes(&mut profile, a.raw, &[]);
        Ok(profile)
    }

    fn get_club(&self, uid: u32) -> Res<Value> {
        let conn = self.conn()?;
        let club = conn.clubs.get(uid).ok_or_else(|| not_found(Entity::Club, uid))?;
        let details = conn.session.club_details(club).map_err(err)?.ok_or_else(data_changed)?;
        Ok(json!(details))
    }

    fn list_nations(&self, a: QueryArgs) -> Res<Value> {
        let conn = self.conn()?;
        let needle = a.query.to_lowercase();
        let list: Vec<Value> = conn
            .nations()
            .into_iter()
            .filter(|n| needle.is_empty() || n.name.to_lowercase().contains(&needle))
            .map(|n| json!({ "name": n.name, "uid": n.uid }))
            .collect();
        Ok(json!({ "total": list.len(), "nations": list }))
    }

    fn list_fields(&self, a: EntityArgs) -> Res<Value> {
        let conn = self.conn()?;
        let entity = editable_entity(a.entity)?;
        let prefix = a.prefix.unwrap_or_default();
        let fields: Vec<Value> = conn
            .session
            .fields(entity)
            .into_iter()
            .filter(|f| f.key.starts_with(&prefix))
            .map(|f| describe_field(&conn.session, &f))
            .collect();
        Ok(json!({ "entity": entity, "total": fields.len(), "fields": fields }))
    }

    fn read_values(&self, a: ReadArgs) -> Res<Value> {
        let conn = self.conn()?;
        let entity = editable_entity(a.entity)?;
        let (target, name) = conn.target(entity, a.uid)?;
        let fields: Vec<Field> = conn
            .session
            .fields(entity)
            .into_iter()
            .filter(|f| conn.session.field_lock(f).is_none())
            .filter(|f| a.fields.as_ref().is_none_or(|keys| keys.iter().any(|k| f.key == *k || f.key.starts_with(k))))
            .collect();
        let values = conn.session.read_fields(&target, &fields).map_err(err)?;
        let mut out = Map::new();
        for (field, value) in fields.iter().zip(values) {
            let Some(value) = value.filter(|&v| field.is_plausible(v)) else { continue };
            if field.kind == Kind::Date && value == 0 {
                continue;
            }
            let shown = if a.raw { json!(value) } else { conn.show(field, value) };
            out.insert(field.key.clone(), shown);
        }
        Ok(json!({ "entity": entity, "uid": a.uid, "name": name, "raw": a.raw, "values": out }))
    }

    // ---------------------------------------------------------------- writing

    fn set_values(&mut self, a: SetArgs) -> Res<Value> {
        let entity = editable_entity(a.entity)?;
        let mut uids: Vec<u32> = a.uids.unwrap_or_default();
        uids.extend(a.uid);
        if uids.is_empty() {
            return Err("Give uid or uids.".into());
        }
        if uids.len() > MOST_TARGETS {
            return Err(format!("At most {MOST_TARGETS} people or clubs per call."));
        }
        if a.edits.is_empty() {
            return Err("Give at least one edit.".into());
        }
        let conn = if a.dry_run { self.conn_mut()? } else { self.writer()? };
        let mut results = Vec::new();
        let (mut written, mut failed) = (0, 0);
        for uid in uids {
            let (target, name) = match conn.target(entity, uid) {
                Ok(found) => found,
                Err(e) => {
                    failed += 1;
                    results.push(json!({ "uid": uid, "ok": false, "error": e }));
                    continue;
                }
            };
            for edit in &a.edits {
                let outcome = conn.set_one(&target, &name, &edit.field, &edit.value, a.raw, a.dry_run);
                match outcome {
                    Ok(mut row) => {
                        if row.get("written").and_then(Value::as_bool) == Some(true) {
                            written += 1;
                        }
                        row["uid"] = json!(uid);
                        row["name"] = json!(name);
                        results.push(row);
                    }
                    Err(e) => {
                        failed += 1;
                        results.push(json!({ "uid": uid, "name": name, "field": edit.field, "ok": false, "error": e }));
                    }
                }
            }
        }
        Ok(json!({
            "dryRun": a.dry_run,
            "written": written,
            "failed": failed,
            "results": results,
            "note": if a.dry_run { "Nothing was written." } else { "Press Continue in FM to see the changes." },
        }))
    }

    fn extend_contract(&mut self, a: ExtendArgs) -> Res<Value> {
        let entity = a.entity.unwrap_or(Entity::Player);
        if !matches!(entity, Entity::Player | Entity::Staff) {
            return Err("Only players and staff have contracts.".into());
        }
        if !(1..=10).contains(&a.years) {
            return Err("years must be 1 to 10.".into());
        }
        let conn = self.writer()?;
        let (target, name) = conn.target(entity, a.uid)?;
        let change = conn.session.extend_contract(&target, a.years).map_err(err)?;
        let field = conn.session.field(entity, &change.field).map_err(err)?;
        let (from, to) = (conn.show(&field, change.old), conn.show(&field, change.new));
        conn.note_change(&change, change.new);
        let id = conn.push(entity, a.uid, name, change.field.clone(), from, to, Undo::Field { target, change });
        Ok(conn.entry_json(id))
    }

    fn heal(&mut self, uid: u32) -> Res<Value> {
        let conn = self.writer()?;
        let player = conn.players.get(uid).ok_or_else(|| not_found(Entity::Player, uid))?;
        let name = player.name.clone();
        let plan = conn.session.plan_heal(player).map_err(err)?;
        let done = conn.session.apply_heal(&plan).map_err(err)?;
        let id =
            conn.push(Entity::Player, uid, name, "injuries".into(), json!(done.injuries), json!(0), Undo::Heal(done));
        Ok(conn.entry_json(id))
    }

    fn lift_bans(&mut self, uid: u32) -> Res<Value> {
        let conn = self.writer()?;
        let player = conn.players.get(uid).ok_or_else(|| not_found(Entity::Player, uid))?;
        let name = player.name.clone();
        let plan = conn.session.plan_lift_bans(player).map_err(err)?;
        let done = conn.session.apply_lift_bans(&plan).map_err(err)?;
        let id = conn.push(Entity::Player, uid, name, "bans".into(), json!(done.bans), json!(0), Undo::Lift(done));
        Ok(conn.entry_json(id))
    }

    fn prevent_retirement(&mut self, uid: u32) -> Res<Value> {
        let conn = self.writer()?;
        let player = conn.players.get(uid).ok_or_else(|| not_found(Entity::Player, uid))?;
        let name = player.name.clone();
        let plan = conn.session.plan_keep_playing(player).map_err(err)?;
        let done = conn.session.apply_retirement(&plan).map_err(err)?;
        let from = json!(done.date);
        let id = conn.push(Entity::Player, uid, name, "retirement".into(), from, Value::Null, Undo::Retirement(done));
        Ok(conn.entry_json(id))
    }

    fn get_names(&self, a: PersonArgs) -> Res<Value> {
        let conn = self.conn()?;
        let names = match a.entity.unwrap_or(Entity::Player) {
            Entity::Player => {
                let p = conn.players.get(a.uid).ok_or_else(|| not_found(Entity::Player, a.uid))?;
                conn.session.player_names(p).map_err(err)?
            }
            Entity::Staff => {
                let s = conn.staff.get(a.uid).ok_or_else(|| not_found(Entity::Staff, a.uid))?;
                conn.session.staff_names(s).map_err(err)?
            }
            _ => return Err("Only players and staff have names to change.".into()),
        };
        Ok(json!(names))
    }

    fn rename(&mut self, a: RenameArgs) -> Res<Value> {
        let entity = a.entity.unwrap_or(Entity::Player);
        let conn = self.writer()?;
        let to = a.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
        let (plan, old_name) = match entity {
            Entity::Player => {
                let p = conn.players.get(a.uid).ok_or_else(|| not_found(Entity::Player, a.uid))?;
                (conn.session.plan_player_name(p, a.kind, to).map_err(err)?, p.name.clone())
            }
            Entity::Staff => {
                let s = conn.staff.get(a.uid).ok_or_else(|| not_found(Entity::Staff, a.uid))?;
                (conn.session.plan_staff_name(s, a.kind, to).map_err(err)?, s.name.clone())
            }
            _ => return Err("Only players and staff have names to change.".into()),
        };
        let done = conn.session.apply_name_change(&plan).map_err(err)?;
        let what = format!("name.{}", a.kind.key());
        let id = conn.push(entity, a.uid, old_name, what, Value::Null, json!(to), Undo::Name(done));
        let mut entry = conn.entry_json(id);
        entry["note"] = json!("Search results keep the old name until fm_reload.");
        Ok(entry)
    }

    fn change_log(&self) -> Res<Value> {
        let conn = self.conn()?;
        let rows: Vec<Value> = conn.log.iter().rev().map(|e| conn.entry_json(e.id)).collect();
        Ok(json!({ "total": rows.len(), "changes": rows }))
    }

    fn undo(&mut self, id: usize) -> Res<Value> {
        let conn = self.writer()?;
        let index = conn.log.iter().position(|e| e.id == id).ok_or_else(|| format!("No change with id {id}."))?;
        if conn.log[index].undone {
            return Err(format!("Change {id} is undone already."));
        }
        let session = &conn.session;
        match &conn.log[index].undo {
            Undo::Field { target, change } => {
                let back = session.revert(target, change).map_err(err)?;
                let change = change.clone();
                conn.note_change(&change, back.new);
            }
            Undo::Heal(done) => session.undo_heal(done).map_err(err)?,
            Undo::Lift(done) => session.undo_lift_bans(done).map_err(err)?,
            Undo::Retirement(done) => session.undo_retirement(done).map_err(err)?,
            Undo::Name(done) => session.undo_name_change(done).map_err(err)?,
        }
        conn.log[index].undone = true;
        Ok(conn.entry_json(id))
    }
}

impl Conn {
    fn load(session: Session, log: Vec<Entry>) -> Res<Self> {
        session.recheck();
        let players = PlayerIndex::new(session.players().map_err(err)?);
        let staff = StaffIndex::new(session.staff().map_err(err)?);
        let clubs = ClubIndex::new(session.clubs().map_err(err)?);
        Ok(Self { session, players, staff, clubs, log })
    }

    fn target(&self, entity: Entity, uid: u32) -> Res<(Target, String)> {
        match entity {
            Entity::Player => self.players.get(uid).map(|p| (p.target(), p.name.clone())),
            Entity::Staff => self.staff.get(uid).map(|s| (s.target(), s.name.clone())),
            Entity::Club => self.clubs.get(uid).map(|c| (c.target(), c.name.clone())),
            Entity::NationalTeam | Entity::Competition => None,
        }
        .ok_or_else(|| not_found(entity, uid))
    }

    /// The `hits` whose personality keeps to `bounds`. Personality is not in the lists read at connection, so it is
    /// read from the game for each hit; one that cannot be read now (moved, or gone) is left out.
    fn keep_personality<'a, T>(
        &self,
        hits: Vec<&'a T>,
        entity: Entity,
        bounds: &[AttributeBound],
        target: impl Fn(&T) -> Target,
    ) -> Res<Vec<&'a T>> {
        if bounds.is_empty() {
            return Ok(hits);
        }
        let fields: Vec<Field> = bounds
            .iter()
            .map(|b| self.session.field(entity, &format!("personality.{}", b.key)))
            .collect::<Result<_, _>>()
            .map_err(|e| format!("Personality cannot be searched on this game build: {e}"))?;
        Ok(hits
            .into_iter()
            .filter(|hit| {
                let Ok(values) = self.session.read_fields(&target(hit), &fields) else { return false };
                bounds.iter().zip(&fields).zip(values).all(|((bound, field), value)| match value {
                    Some(value) if value > 0 && field.is_plausible(value) => {
                        let shown = field.scale.shown(value);
                        bound.min.is_none_or(|min| shown >= i64::from(min))
                            && bound.max.is_none_or(|max| shown <= i64::from(max))
                    }
                    _ => false,
                })
            })
            .collect())
    }

    /// A player's second nationalities, by name as the game has them: read from the game, since the lists read at
    /// connection hold his first only. None when they cannot be read now.
    fn second_nations(&self, p: &PlayerSummary) -> Option<Vec<String>> {
        let ties = self.session.relations(p).ok()?;
        Some(ties.into_iter().filter(|t| t.tie == Tie::Nationality).filter_map(|t| t.name).collect())
    }

    /// The `hits` whose first or second nationality's name holds `nation`, accents and case ignored, as the core's
    /// nation filter matches first ones.
    fn keep_nationality<'a>(&self, hits: Vec<&'a PlayerSummary>, nation: &str) -> Vec<&'a PlayerSummary> {
        let wanted = fold(nation);
        let matches = |name: &str| fold(name).contains(&wanted);
        hits.into_iter()
            .filter(|p| {
                p.nation.as_deref().is_some_and(matches)
                    || self.second_nations(p).is_some_and(|names| names.iter().any(|n| matches(n)))
            })
            .collect()
    }

    /// Where a player is on loan, if he is: none when he is not, or when the game's loans cannot be read.
    fn loan(&self, p: &PlayerSummary) -> Option<LoanDetails> {
        self.session.loan(p).ok().flatten()
    }

    /// The club that owns a player: his parent club while he is on loan, else the club he is at.
    fn owner(&self, p: &PlayerSummary) -> Option<u32> {
        match self.loan(p) {
            Some(loan) => loan.parent_uid,
            None => p.club_uid,
        }
    }

    /// A search row or profile summary of a player: the core's summary, with what it keeps out of its JSON and an
    /// agent needs for transfers, his second nationalities, and his loan if he is on one.
    fn player_row(&self, p: &PlayerSummary) -> Value {
        let mut row = player_row(p);
        row["secondNations"] = json!(self.second_nations(p));
        row["loan"] = match self.loan(p) {
            Some(loan) => json!({
                "ownedBy": loan.parent, "ownedByUid": loan.parent_uid,
                "loanedTo": loan.club, "loanedToUid": loan.club_uid,
                "until": loan.until.map(|d| date_text(d.to_number())),
            }),
            None => Value::Null,
        };
        row
    }

    fn nations(&self) -> Vec<Nation> {
        let players = self.players.iter().map(|p| (p.nation_address, p.nation.as_deref(), p.nation_uid));
        let staff = self.staff.iter().map(|s| (s.nation_address, s.nation.as_deref(), s.nation_uid));
        nations(players.chain(staff))
    }

    /// A stored value as the game shows it.
    fn show(&self, field: &Field, stored: i64) -> Value {
        match field.kind {
            Kind::Date => date_text(stored),
            Kind::Pointer if field.key == "nation" => self
                .nations()
                .into_iter()
                .find(|n| n.address as i64 == stored)
                .map_or_else(|| json!(format!("0x{stored:X}")), |n| json!(n.name)),
            Kind::Pointer => json!(format!("0x{stored:X}")),
            _ if field.blank == Some(stored) => Value::Null,
            _ => json!(field.scale.shown(stored)),
        }
    }

    /// The stored value `value` asks `field` to be set to.
    fn parse(&self, field: &Field, value: &Value, raw: bool) -> Res<i64> {
        let key = &field.key;
        // Clients that can only send text (the schema asks for text, for models whose function calling takes no
        // "any" type) give a blank as an empty string or "null"; JSON null is taken too.
        let blank = match value {
            Value::Null => true,
            Value::String(s) => matches!(s.trim().to_lowercase().as_str(), "" | "null" | "none" | "blank"),
            _ => false,
        };
        if blank {
            return field.blank.ok_or_else(|| format!("{key} cannot be blank."));
        }
        match field.kind {
            Kind::Date => match value {
                Value::Number(n) => n.as_i64().ok_or_else(|| format!("{key}: not a date")),
                Value::String(s) => parse_date(s).ok_or_else(|| format!("{key}: dates are YYYY-MM-DD, not {s:?}")),
                _ => Err(format!("{key}: dates are YYYY-MM-DD")),
            },
            Kind::Pointer => {
                let text = value.as_str().ok_or_else(|| format!("{key}: give a name or a 0x address"))?;
                if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                    return i64::from_str_radix(hex, 16).map_err(|_| format!("{key}: bad address {text}"));
                }
                if key != "nation" {
                    return Err(format!("{key}: only a 0x address can be given"));
                }
                let wanted = text.trim().to_lowercase();
                let all = self.nations();
                let found = all.iter().find(|n| n.name.to_lowercase() == wanted).or_else(|| {
                    let mut partial = all.iter().filter(|n| n.name.to_lowercase().contains(&wanted));
                    match (partial.next(), partial.next()) {
                        (Some(one), None) => Some(one),
                        _ => None,
                    }
                });
                found
                    .map(|n| n.address as i64)
                    .ok_or_else(|| format!("No single nation matches {text:?}; see fm_list_nations."))
            }
            _ => {
                let number = match value {
                    Value::Bool(b) => i64::from(*b),
                    Value::Number(n) => n
                        .as_i64()
                        .or_else(|| n.as_f64().map(|f| f.round() as i64))
                        .ok_or_else(|| format!("{key}: not a number"))?,
                    Value::String(s) => parse_number(s).ok_or_else(|| format!("{key}: not a number: {s}"))?,
                    _ => return Err(format!("{key}: not a number")),
                };
                Ok(if raw { number } else { field.scale.stored(number) })
            }
        }
    }

    /// Sets one field of one person or club; with `dry_run`, only says what it would do.
    fn set_one(
        &mut self,
        target: &Target,
        name: &str,
        key: &str,
        value: &Value,
        raw: bool,
        dry_run: bool,
    ) -> Res<Value> {
        let field = self.session.field(target.entity, key).map_err(err)?;
        if let Some(lock) = self.session.field_lock(&field) {
            return Err(format!("{key} cannot be written now: {lock}"));
        }
        let stored = self.parse(&field, value, raw)?;
        if !field.takes(stored) {
            let (min, max) = shown_range(&field);
            return Err(format!("{key}: {value} is out of range ({min} to {max})"));
        }
        let current = self.session.read_field(target, &field).map_err(err)?;
        let (from, to) = (self.show(&field, current), self.show(&field, stored));
        if current == stored {
            return Ok(
                json!({ "field": key, "ok": true, "written": false, "from": from, "to": to, "note": "unchanged" }),
            );
        }
        if dry_run {
            return Ok(json!({ "field": key, "ok": true, "written": false, "from": from, "to": to }));
        }
        let change = self.session.write_field(target, &field, stored).map_err(err)?;
        let from = self.show(&field, change.old);
        self.note_change(&change, change.new);
        let id = self.push(
            target.entity,
            target.uid,
            name.to_owned(),
            key.to_owned(),
            from.clone(),
            to.clone(),
            Undo::Field { target: *target, change },
        );
        Ok(json!({ "field": key, "ok": true, "written": true, "from": from, "to": to, "changeId": id }))
    }

    /// Keeps the search lists in step with a value just written.
    fn note_change(&mut self, change: &Change, value: i64) {
        let value = if change.field.starts_with("attribute.") {
            self.session.field(change.entity, &change.field).map_or(value, |f| f.scale.shown(value))
        } else {
            value
        };
        let today = self.session.game_date();
        match change.entity {
            Entity::Player => self.players.update(change.uid, |p| {
                p.note_change(&change.field, value);
                if change.field == "date_of_birth" {
                    p.note_birth(today);
                }
            }),
            Entity::Staff => self.staff.update(change.uid, |s| s.note_change(&change.field, value)),
            Entity::Club => self.clubs.update(change.uid, |c| c.note_change(&change.field, value)),
            Entity::NationalTeam | Entity::Competition => false,
        };
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        entity: Entity,
        uid: u32,
        name: String,
        what: String,
        from: Value,
        to: Value,
        undo: Undo,
    ) -> usize {
        let id = self.log.last().map_or(1, |e| e.id + 1);
        self.log.push(Entry { id, at_ms: now_ms(), entity, uid, name, what, from, to, undo, undone: false });
        id
    }

    fn entry_json(&self, id: usize) -> Value {
        let Some(e) = self.log.iter().find(|e| e.id == id) else { return Value::Null };
        json!({
            "changeId": e.id,
            "atMs": e.at_ms,
            "entity": e.entity,
            "uid": e.uid,
            "name": e.name,
            "change": e.what,
            "from": e.from,
            "to": e.to,
            "undone": e.undone,
        })
    }
}

// -------------------------------------------------------------------- helpers

/// One page of `hits`, each row as `row` writes it.
fn page<T>(hits: &[&T], limit: Option<usize>, offset: Option<usize>, row: impl Fn(&T) -> Value) -> Value {
    let limit = limit.unwrap_or(25).clamp(1, MOST_ROWS);
    let offset = offset.unwrap_or(0);
    let rows: Vec<Value> = hits.iter().skip(offset).take(limit).map(|hit| row(hit)).collect();
    json!({ "total": hits.len(), "offset": offset, "rows": rows })
}

/// A player's transfer value in pounds, as the game shows it: none where he is not for sale (the game keeps
/// [`NOT_FOR_SALE`] for that) or the game keeps no value (-1, as for this year's youth intake). As FMLibreEditor's
/// own scouting reads it.
fn known_value(stored: Option<i32>) -> Option<i32> {
    stored.filter(|&value| value >= 0 && value != NOT_FOR_SALE)
}

fn transfer_value(p: &PlayerSummary) -> Option<i32> {
    known_value(p.transfer_value)
}

/// A search row or profile summary of a player: the core's summary, with what it keeps out of its JSON and an agent
/// needs for transfers.
fn player_row(p: &PlayerSummary) -> Value {
    let mut row = json!(p);
    name_transfer_value(&mut row, p.transfer_value);
    row["madeByGame"] = json!(p.made_by_game);
    row
}

/// Gives a player's JSON (a row, or a profile holding his summary) his transfer value as `transferValue`, the name this
/// server has used since 0.1.4, with `notForSale`. From FMLibreEditor v0.5.7 the core writes the value itself, as
/// `value`; that copy goes, so the value appears once.
fn name_transfer_value(json: &mut Value, stored: Option<i32>) {
    let Some(object) = json.as_object_mut() else { return };
    object.remove("value");
    object.insert("transferValue".into(), json!(known_value(stored)));
    object.insert("notForSale".into(), json!(stored == Some(NOT_FOR_SALE)));
}

/// Sorts `items` by `value`, stably; those without a value go last whichever way.
fn sort_by_value<T>(items: &mut [T], value: impl Fn(&T) -> Option<i64>, ascending: bool) {
    items.sort_by(|a, b| match (value(a), value(b)) {
        (Some(a), Some(b)) if ascending => a.cmp(&b),
        (Some(a), Some(b)) => b.cmp(&a),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

/// The goalkeeping attributes, which say nothing about an outfield player.
fn goalkeeping_attributes() -> &'static [&'static str] {
    ATTRIBUTE_GROUPS.iter().find(|(group, _)| *group == "goalkeeping").map_or(&[], |(_, keys)| keys)
}

/// Makes a profile's attributes plain values as FM shows them (1-20), and leaves out those in `drop`; with `raw`,
/// leaves them all as the core gives them, stored value beside shown one.
fn shorten_attributes(profile: &mut Value, raw: bool, drop: &[&str]) {
    if raw {
        return;
    }
    let Some(attributes) = profile.get_mut("attributes").and_then(Value::as_object_mut) else { return };
    attributes.retain(|key, _| !drop.contains(&key.as_str()));
    for value in attributes.values_mut() {
        if let Some(shown) = value.get("value").cloned() {
            *value = shown;
        }
    }
}

/// Puts a `name` (or `...Name`) beside each code in a player profile's contract, so neither the agent nor the user
/// has to guess what a number means. Codes without a known name get null; the number stays.
fn name_player_codes(details: &mut Value) {
    let Some(contract) = details.get_mut("contract").and_then(Value::as_object_mut) else { return };
    let code = |value: Option<&Value>| value.and_then(Value::as_u64);
    let name = |name: Option<&'static str>| json!(name);
    let status = code(contract.get("squadStatus")).and_then(|c| u8::try_from(c).ok());
    contract.insert("squadStatusName".into(), name(status.and_then(squad_status_name)));
    let kind = code(contract.get("contractType")).and_then(|c| u8::try_from(c).ok());
    contract.insert("contractTypeName".into(), name(kind.and_then(contract_type_name)));
    for clause in contract.get_mut("clauses").and_then(Value::as_array_mut).into_iter().flatten() {
        let kind = code(clause.get("kind")).and_then(|c| u16::try_from(c).ok());
        clause["name"] = name(kind.and_then(clause_name));
    }
    for concern in contract.get_mut("concerns").and_then(Value::as_array_mut).into_iter().flatten() {
        let kind = code(concern.get("kind")).and_then(|c| u8::try_from(c).ok());
        concern["kindName"] = name(kind.and_then(concern_kind_name));
    }
}

/// Moves the personality bounds out of `bounds`, an attribute filter of `who` (players or staff) whose attributes are
/// `groups`, and returns them: the core's filter knows attributes only. Refuses a key that is neither, rather than
/// letting the core's filter match no one without a word.
fn take_personality(
    bounds: &mut Vec<AttributeBound>,
    groups: &[(&str, &[&str])],
    who: &str,
) -> Res<Vec<AttributeBound>> {
    let attributes = || groups.iter().flat_map(|(_, keys)| keys.iter().copied());
    if let Some(unknown) =
        bounds.iter().find(|b| !PERSONALITY.contains(&b.key.as_str()) && !attributes().any(|k| k == b.key))
    {
        return Err(format!(
            "Unknown attribute {:?} in filter.attributes. Attributes of {who}: {}. Personality: {}.",
            unknown.key,
            attributes().collect::<Vec<_>>().join(", "),
            PERSONALITY.join(", "),
        ));
    }
    let (personality, rest) = std::mem::take(bounds).into_iter().partition(|b| PERSONALITY.contains(&b.key.as_str()));
    *bounds = rest;
    Ok(personality)
}

/// Refuses parameters that `tool`'s input schema does not name, at any depth, listing the ones it does.
fn check_parameters(tool: &str, args: &Value) -> Res<()> {
    let tools = tool_list();
    let Some(schema) = tools.as_array().into_iter().flatten().find(|t| t["name"] == tool) else { return Ok(()) };
    let mut problems = Vec::new();
    unknown_parameters(args, &schema["inputSchema"], "", &mut problems);
    if problems.is_empty() { Ok(()) } else { Err(problems.join(" ")) }
}

fn unknown_parameters(value: &Value, schema: &Value, at: &str, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            let Some(known) = schema.get("properties").and_then(Value::as_object) else { return };
            for (key, sub) in map {
                let path = if at.is_empty() { key.clone() } else { format!("{at}.{key}") };
                match known.get(key) {
                    Some(sub_schema) => unknown_parameters(sub, sub_schema, &path, out),
                    None => {
                        let names: Vec<&str> = known.keys().map(String::as_str).collect();
                        let place = if at.is_empty() { "this tool".to_owned() } else { at.to_owned() };
                        out.push(format!("Unknown parameter {path}: {place} takes {}.", names.join(", ")));
                    }
                }
            }
        }
        Value::Array(items) => {
            if let Some(item) = schema.get("items") {
                for (i, sub) in items.iter().enumerate() {
                    unknown_parameters(sub, item, &format!("{at}[{i}]"), out);
                }
            }
        }
        _ => {}
    }
}

fn not_found(entity: Entity, uid: u32) -> String {
    format!("No {entity} with uid {uid} in the lists read from the game (fm_reload if the game moved on).")
}

fn data_changed() -> String {
    "This data changed in the game while it was read; call fm_reload and try again.".into()
}

fn editable_entity(entity: Entity) -> Res<Entity> {
    match entity {
        Entity::NationalTeam | Entity::Competition => {
            Err("National teams and competitions are not supported by this server yet.".into())
        }
        other => Ok(other),
    }
}

fn date_text(number: i64) -> Value {
    if number <= 0 {
        return Value::Null;
    }
    json!(format!("{:04}-{:02}-{:02}", number / 10000, number / 100 % 100, number % 100))
}

/// A number given as text: "18", "50,000,000", "1.5" (rounded), or true/false/yes/no for a yes/no field.
fn parse_number(text: &str) -> Option<i64> {
    let text = text.trim().replace([',', '_', ' '], "");
    match text.to_lowercase().as_str() {
        "true" | "yes" | "on" => return Some(1),
        "false" | "no" | "off" => return Some(0),
        _ => {}
    }
    text.parse::<i64>().ok().or_else(|| text.parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| f.round() as i64))
}

fn parse_date(text: &str) -> Option<i64> {
    let mut parts = text.trim().split(['-', '/', '.']);
    let (y, m, d) =
        (parts.next()?.parse::<i64>().ok()?, parts.next()?.parse::<i64>().ok()?, parts.next()?.parse::<i64>().ok()?);
    (parts.next().is_none() && (1..=12).contains(&m) && (1..=31).contains(&d)).then_some(y * 10000 + m * 100 + d)
}

fn shown_range(field: &Field) -> (Value, Value) {
    match field.kind {
        Kind::Date => (date_text(field.min), date_text(field.max)),
        Kind::Pointer => (Value::Null, Value::Null),
        _ => (json!(field.scale.shown(field.min)), json!(field.scale.shown(field.max))),
    }
}

fn describe_field(session: &Session, f: &Field) -> Value {
    let (min, max) = shown_range(f);
    let shows = match f.scale {
        Scale::Plain => "as stored",
        Scale::Attribute => "1-20 (stored 0-100)",
        Scale::Percent => "percent 0-100 (stored 0-10000)",
    };
    json!({
        "key": f.key,
        "kind": f.kind,
        "scale": f.scale,
        "shownAs": shows,
        "min": min,
        "max": max,
        "storedMin": f.min,
        "storedMax": f.max,
        "blankAllowed": f.blank.is_some(),
        "choices": f.choices,
        "locked": session.field_lock(f).map(|l| l.to_string()),
    })
}

fn status_notes(read_only: bool, can_write: bool, s: &Session) -> Vec<String> {
    let mut notes = Vec::new();
    if read_only {
        notes.push(format!("Read-only (the default). {HOW_TO_ALLOW_EDITS}"));
    } else if !can_write {
        notes.push(
            "The game could only be opened for reading. Run the MCP client as the same user as FM \
                    (or as administrator for the Game Pass build)."
                .to_owned(),
        );
    }
    if !s.known_build() && !s.writes_allowed() {
        notes.push(
            "This FM27 build has no FMLibreEditor profile yet: writes are off. Update fmlibre-mcp, or \
                    call fm_allow_unknown_build if the user accepts the risk."
                .to_owned(),
        );
    }
    if s.save_changed() {
        notes.push("The game loaded a save since the lists were read: call fm_reload.".to_owned());
    }
    if !read_only {
        notes.push(
            "Do not edit while the FMLibreEditor app is also editing this game: they do not know about each \
                    other's changes."
                .to_owned(),
        );
    }
    notes.push("Back up the save before large edits; use offline single-player saves only.".to_owned());
    notes
}

// -------------------------------------------------------------------- arguments

#[derive(Deserialize)]
struct Uid {
    uid: u32,
}

#[derive(Deserialize)]
struct ProfileArgs {
    uid: u32,
    #[serde(default)]
    raw: bool,
}

#[derive(Deserialize)]
struct UndoArgs {
    id: usize,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct QueryArgs {
    query: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchArgs<F, O> {
    #[serde(default)]
    query: String,
    limit: Option<usize>,
    offset: Option<usize>,
    filter: Option<F>,
    order: Option<O>,
}

/// The player filter: the core's, and bounds on the transfer value, which the core's leaves out.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PlayerFilterArgs {
    #[serde(flatten)]
    core: PlayerFilter,
    min_transfer_value: Option<i64>,
    max_transfer_value: Option<i64>,
    /// Whether `nation` also matches second nationalities.
    #[serde(default)]
    include_second_nationalities: bool,
    /// Only players this club owns: those at it, and those it has out on loan; not those on loan at it.
    owned_by_club_uid: Option<u32>,
}

/// The player order: one of the core's sort keys, or transferValue, which this server sorts by itself.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlayerOrderArgs {
    by: Option<String>,
    #[serde(default)]
    ascending: bool,
}

#[derive(Deserialize)]
struct EntityArgs {
    entity: Entity,
    prefix: Option<String>,
}

#[derive(Deserialize)]
struct ReadArgs {
    entity: Entity,
    uid: u32,
    fields: Option<Vec<String>>,
    #[serde(default)]
    raw: bool,
}

#[derive(Deserialize)]
struct EditArg {
    field: String,
    value: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetArgs {
    entity: Entity,
    uid: Option<u32>,
    uids: Option<Vec<u32>>,
    edits: Vec<EditArg>,
    #[serde(default)]
    raw: bool,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize)]
struct ExtendArgs {
    entity: Option<Entity>,
    uid: u32,
    years: i64,
}

#[derive(Deserialize)]
struct PersonArgs {
    entity: Option<Entity>,
    uid: u32,
}

#[derive(Deserialize)]
struct RenameArgs {
    entity: Option<Entity>,
    uid: u32,
    kind: NameKind,
    name: Option<String>,
}

// -------------------------------------------------------------------- tool list

/// Nation names come from the game's own database, in the language FM is set to.
const NATION_TEXT: &str = "Part of the nation's name as the game shows it, in the game's display language \
                           (see fm_list_nations).";

pub fn tool_list() -> Value {
    let entity = json!({ "type": "string", "enum": ["player", "staff", "club"] });
    let person = json!({ "type": "string", "enum": ["player", "staff"], "description": "player when left out" });
    let uid = json!({ "type": "integer", "minimum": 0, "description": "The uid from a search result." });
    let bounds = |groups: &[(&str, &[&str])]| {
        let keys: Vec<&str> = groups.iter().flat_map(|(_, keys)| keys.iter().copied()).chain(PERSONALITY).collect();
        json!({
            "type": "array",
            "description": "Bounds on attributes and personality as shown in game (1-20), all of which must hold. \
                Personality (professionalism, ambition...) is read from the game per candidate: combine it with other \
                filters, or a search of everyone can take a few seconds.",
            "items": { "type": "object", "properties": {
                "key": { "type": "string", "enum": keys },
                "min": { "type": "integer", "minimum": 1, "maximum": 20 },
                "max": { "type": "integer", "minimum": 1, "maximum": 20 } }, "required": ["key"] }
        })
    };
    let date = json!({ "type": "object", "description": "A date", "properties": {
        "year": { "type": "integer" }, "month": { "type": "integer" }, "day": { "type": "integer" } } });
    let paging = |filter: Value, order: Option<Value>| {
        let mut props = json!({
            "query": { "type": "string", "description": "Part of a name; empty or left out for everyone." },
            "limit": { "type": "integer", "minimum": 1, "maximum": MOST_ROWS, "description": "25 when left out" },
            "offset": { "type": "integer", "minimum": 0, "description": "0 when left out" },
            "filter": filter,
        });
        if let Some(order) = order {
            props["order"] = order;
        }
        json!({ "type": "object", "properties": props })
    };
    let player_filter = json!({ "type": "object", "properties": {
        "position": { "type": "string", "enum": ["gk","sw","dl","dc","dr","dm","ml","mc","mr","aml","amc","amr","st","wbl","wbr"],
                      "description": "Players rated 15+ (accomplished) in this position." },
        "minAge": { "type": "integer" }, "maxAge": { "type": "integer" },
        "minCurrentAbility": { "type": "integer", "description": "CA, 1-200" },
        "minPotentialAbility": { "type": "integer", "description": "PA, 1-200" },
        "nation": { "type": "string", "description": NATION_TEXT }, "club": { "type": "string" }, "clubUid": { "type": "integer" },
        "freeAgents": { "type": "boolean" }, "contractExpiresBy": date,
        "transferListed": { "type": "boolean" }, "loanListed": { "type": "boolean" },
        "ownedByClubUid": { "type": "integer", "description": "Only players this club owns: those at it and those it \
            has out on loan, but not players on loan at it from other clubs (clubUid finds everyone at a club now)." },
        "madeByGame": { "type": "boolean", "description": "true: only players the game generated (newgens, such as \
            youth intakes); false: only the database's own, real players." },
        "includeSecondNationalities": { "type": "boolean", "description": "With nation: also find players whose \
            second nationality matches (for EU or national-team eligibility). Read from the game per candidate, so \
            combine it with other filters." },
        "minTransferValue": { "type": "integer", "description": "Pounds. Keeps only players with a transfer value: \
            none who are not for sale." },
        "maxTransferValue": { "type": "integer", "description": "Pounds. Keeps only players with a transfer value: \
            none who are not for sale." },
        "women": { "type": "boolean" }, "attributes": bounds(ATTRIBUTE_GROUPS) } });
    let staff_filter = json!({ "type": "object", "properties": {
        "job": { "type": "integer" }, "minAge": { "type": "integer" }, "maxAge": { "type": "integer" },
        "minCurrentAbility": { "type": "integer" }, "minPotentialAbility": { "type": "integer" },
        "nation": { "type": "string", "description": NATION_TEXT }, "club": { "type": "string" }, "unemployed": { "type": "boolean" },
        "contractExpiresBy": date, "women": { "type": "boolean" }, "attributes": bounds(STAFF_ATTRIBUTE_GROUPS) } });
    let club_filter = json!({ "type": "object", "properties": {
        "women": { "type": "boolean" }, "nation": { "type": "string", "description": NATION_TEXT }, "leagueUid": { "type": "integer" },
        "minReputation": { "type": "integer" }, "maxReputation": { "type": "integer" } } });
    let player_order = json!({ "type": "object", "properties": {
        "by": { "type": "string", "enum": ["currentAbility","potentialAbility","age","name","nation","club","contractExpires","transferValue"],
                "description": "transferValue puts players without one (not for sale) last either way." },
        "ascending": { "type": "boolean" } } });
    let staff_order = json!({ "type": "object", "properties": {
        "by": { "type": "string", "enum": ["currentAbility","potentialAbility","age","name","nation","club"] },
        "ascending": { "type": "boolean" } } });
    let just_uid = json!({ "type": "object", "properties": { "uid": uid }, "required": ["uid"] });
    let profile = json!({ "type": "object", "properties": { "uid": uid,
        "raw": { "type": "boolean", "description": "Attributes as stored (0-100) beside their 1-20 values, and a \
            player's goalkeeping attributes even if he is not a goalkeeper." } }, "required": ["uid"] });
    let ro = json!({ "readOnlyHint": true });
    let rw = json!({ "readOnlyHint": false, "destructiveHint": true });

    let tool = |name: &str, description: &str, schema: Value, annotations: &Value| json!({ "name": name, "description": description, "inputSchema": schema, "annotations": annotations });
    let empty = json!({ "type": "object", "properties": {} });

    json!([
        tool(
            "fm_connect",
            "Attach to the running FM27 (a save must be loaded) and read every player, member of staff \
              and club. Returns the build, in-game date, counts, the human manager(s) and whether editing is possible.",
            empty.clone(),
            &ro
        ),
        tool("fm_status", "Connection state, in-game date and whether edits can be written now.", empty.clone(), &ro),
        tool(
            "fm_reload",
            "Read the game's lists again: after days have passed in game, or after the game loaded a save.",
            empty.clone(),
            &ro
        ),
        tool(
            "fm_allow_unknown_build",
            "Allow writing to an FM27 build FMLibreEditor has no profile for, as far as its \
              safety checks pass. Only with the user's explicit consent.",
            empty.clone(),
            &rw
        ),
        tool(
            "fm_search_players",
            "Search players by name and filters; best current ability first unless ordered \
              otherwise. Rows: uid, name, age, nation, club, positions, contract end, CA, PA, transferValue (pounds; null when \
              not for sale or unknown), notForSale, madeByGame (a newgen the game generated), secondNations \
              (his other nationalities) and loan (who \
              owns him and where he is on loan, null when he is not on loan). Nation names are in the game's display language.",
            paging(player_filter, Some(player_order)),
            &ro
        ),
        tool(
            "fm_search_staff",
            "Search non-playing staff (managers, coaches, scouts, physios...) by name and filters.",
            paging(staff_filter, Some(staff_order)),
            &ro
        ),
        tool(
            "fm_search_clubs",
            "Search clubs by name and filters; highest reputation first.",
            paging(club_filter, None),
            &ro
        ),
        tool(
            "fm_get_player",
            "A player's full profile: attributes, positions, personality, contract (squad status, contract type, \
              clauses and reasons he is unhappy each come with a name beside their code), injuries, bans, loan, \
              reputation and more, in one object. Attributes are 1-20 values; an outfield player's goalkeeping \
              attributes are left out (raw gives both). transferValue is his value in pounds (the game's own \
              valuation), null when he is not for sale (notForSale) or has none; askingPrice is a price his club \
              sets itself, and is usually null.",
            profile.clone(),
            &ro
        ),
        tool(
            "fm_get_staff",
            "A member of staff's full profile, in one object; attributes as 1-20 values (raw gives the stored ones too).",
            profile,
            &ro,
        ),
        tool(
            "fm_get_club",
            "A club's profile: finances, stadium, reputation, facilities and more.",
            just_uid.clone(),
            &ro
        ),
        tool(
            "fm_list_nations",
            "Nations as the game names them, in the game's display language (e.g. 瑞典 for Sweden \
              when FM runs in Chinese): use these names for nation filters and for the nation field.",
            json!({ "type": "object", "properties": { "query": { "type": "string" } } }),
            &ro
        ),
        tool(
            "fm_list_fields",
            "The fields fm_read_values / fm_set_values know for an entity: key, type, range as \
              shown in game, allowed choices, and whether a safety check locks it on this build.",
            json!({ "type": "object", "properties": { "entity": entity,
                 "prefix": { "type": "string", "description": "Only keys starting with this, e.g. attribute., contract., finance." } },
                 "required": ["entity"] }),
            &ro
        ),
        tool(
            "fm_read_values",
            "Current values of a player's, staff member's or club's editable fields, as shown in game \
              (attributes 1-20, dates YYYY-MM-DD, money in pounds).",
            json!({ "type": "object", "properties": { "entity": entity, "uid": uid,
                 "fields": { "type": "array", "items": { "type": "string" }, "description": "Keys or key prefixes; all when left out." },
                 "raw": { "type": "boolean", "description": "Stored values instead of shown ones." } },
                 "required": ["entity", "uid"] }),
            &ro
        ),
        tool(
            "fm_set_values",
            "Write fields of one or many players, staff or clubs. Values as shown in game unless raw. \
              Each edit is checked and written on its own; failures change nothing. Every write is logged for fm_undo. \
              Use dryRun first to preview. The game shows changes after Continue.",
            json!({ "type": "object", "properties": {
                 "entity": entity, "uid": uid,
                 "uids": { "type": "array", "items": { "type": "integer" }, "maxItems": MOST_TARGETS },
                 "edits": { "type": "array", "minItems": 1, "items": { "type": "object", "properties": {
                     "field": { "type": "string", "description": "A key from fm_list_fields, e.g. attribute.finishing, current_ability, contract.wage, finance.balance" },
                     "value": { "type": "string", "description": "The new value as text: a number such as 18 or \
                         50000000, YYYY-MM-DD for a date, a nation's name for nation, true or false for a yes/no \
                         field, or empty to blank a field that can be blank." } },
                     "required": ["field", "value"] } },
                 "raw": { "type": "boolean" }, "dryRun": { "type": "boolean" } },
                 "required": ["entity", "edits"] }),
            &rw
        ),
        tool(
            "fm_extend_contract",
            "Make a player's or staff member's contract end some years later.",
            json!({ "type": "object", "properties": { "entity": person, "uid": uid,
                 "years": { "type": "integer", "minimum": 1, "maximum": 10 } }, "required": ["uid", "years"] }),
            &rw
        ),
        tool("fm_heal_player", "Heal all of a player's current injuries.", just_uid.clone(), &rw),
        tool("fm_lift_bans", "Lift all of a player's current bans.", just_uid.clone(), &rw),
        tool(
            "fm_prevent_retirement",
            "Take a player's planned retirement out of the game's plans.",
            just_uid.clone(),
            &rw
        ),
        tool(
            "fm_get_names",
            "A player's or staff member's first, last, common and full name as stored.",
            json!({ "type": "object", "properties": { "entity": person, "uid": uid }, "required": ["uid"] }),
            &ro
        ),
        tool(
            "fm_rename",
            "Change a player's or staff member's first, last, common or full name (null clears a common \
              or full name). Kept in the save once the user saves.",
            json!({ "type": "object", "properties": { "entity": person, "uid": uid,
                 "kind": { "type": "string", "enum": ["first", "last", "common", "full"] },
                 "name": { "type": "string", "description": "The new name; empty clears a common or full name." } },
                 "required": ["uid", "kind", "name"] }),
            &rw
        ),
        tool("fm_change_log", "Every change written through this server since it connected, newest first.", empty, &ro),
        tool(
            "fm_undo",
            "Take back one change from fm_change_log by its changeId.",
            json!({ "type": "object", "properties": { "id": { "type": "integer" } }, "required": ["id"] }),
            &rw
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Walks a schema and notes every place that breaks a rule some clients enforce. Gemini's function calling is
    /// the strictest: one type per node (no type arrays, no anyOf/oneOf/allOf), items on every array, and no $schema,
    /// $ref or additionalProperties. Typeless nodes are refused too, as not every client takes "any".
    fn problems(schema: &Value, at: &str, out: &mut Vec<String>) {
        let Some(node) = schema.as_object() else {
            out.push(format!("{at}: not an object"));
            return;
        };
        for banned in ["anyOf", "oneOf", "allOf", "not", "$ref", "$schema", "additionalProperties", "const", "default"]
        {
            if node.contains_key(banned) {
                out.push(format!("{at}: uses {banned}"));
            }
        }
        match node.get("type") {
            Some(Value::String(kind)) => {
                if kind == "array" {
                    match node.get("items") {
                        Some(items) => problems(items, &format!("{at}[]"), out),
                        None => out.push(format!("{at}: array without items")),
                    }
                }
                if kind == "object" {
                    let properties = node.get("properties").and_then(Value::as_object);
                    for (name, sub) in properties.into_iter().flatten() {
                        problems(sub, &format!("{at}.{name}"), out);
                    }
                    for name in node.get("required").and_then(Value::as_array).into_iter().flatten() {
                        let name = name.as_str().unwrap_or_default();
                        if !properties.is_some_and(|p| p.contains_key(name)) {
                            out.push(format!("{at}: requires {name}, which it does not define"));
                        }
                    }
                }
            }
            Some(other) => out.push(format!("{at}: type is {other}, not one type")),
            None => out.push(format!("{at}: no type")),
        }
    }

    #[test]
    fn every_tool_schema_suits_strict_clients() {
        let tools = tool_list();
        let tools = tools.as_array().expect("a list of tools");
        assert!(!tools.is_empty());
        let mut out = Vec::new();
        let mut names = std::collections::HashSet::new();
        for tool in tools {
            let name = tool["name"].as_str().expect("a name");
            assert!(names.insert(name.to_owned()), "{name} is listed twice");
            assert!(
                name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "{name}: tool names must be letters, digits and _ only"
            );
            assert!(tool["description"].as_str().is_some_and(|d| !d.is_empty()), "{name}: no description");
            assert_eq!(tool["inputSchema"]["type"], "object", "{name}: input is not an object");
            problems(&tool["inputSchema"], name, &mut out);
        }
        assert!(out.is_empty(), "schemas strict clients would refuse:\n{}", out.join("\n"));
    }

    #[test]
    fn transfer_values() {
        assert_eq!(known_value(Some(12_500_000)), Some(12_500_000));
        assert_eq!(known_value(Some(0)), Some(0));
        assert_eq!(known_value(Some(NOT_FOR_SALE)), None);
        assert_eq!(known_value(Some(-1)), None);
        assert_eq!(known_value(None), None);
    }

    #[test]
    fn the_transfer_value_appears_once_under_its_own_name() {
        // As FMLibreEditor v0.5.7's core writes a player: the value as `value`, beside `notForSale`.
        let mut row = json!({ "name": "X", "value": 12_500_000, "notForSale": false });
        name_transfer_value(&mut row, Some(12_500_000));
        assert_eq!(row, json!({ "name": "X", "transferValue": 12_500_000, "notForSale": false }));
        let mut row = json!({ "name": "Y", "value": null, "notForSale": true });
        name_transfer_value(&mut row, Some(NOT_FOR_SALE));
        assert_eq!(row, json!({ "name": "Y", "transferValue": null, "notForSale": true }));
        // And as v0.5.6's wrote him, with no value at all.
        let mut row = json!({ "name": "Z" });
        name_transfer_value(&mut row, Some(-1));
        assert_eq!(row, json!({ "name": "Z", "transferValue": null, "notForSale": false }));
    }

    #[test]
    fn sorting_by_value_puts_unknown_last() {
        let mut items = vec![Some(5), None, Some(20), Some(1), None];
        sort_by_value(&mut items, |v| *v, true);
        assert_eq!(items, vec![Some(1), Some(5), Some(20), None, None]);
        sort_by_value(&mut items, |v| *v, false);
        assert_eq!(items, vec![Some(20), Some(5), Some(1), None, None]);
    }

    #[test]
    fn player_filter_takes_value_bounds_beside_the_core_ones() {
        let filter: PlayerFilterArgs = serde_json::from_value(json!({
            "maxTransferValue": 20_000_000, "position": "dl", "maxAge": 23,
            "attributes": [{ "key": "pace", "min": 15 }],
        }))
        .unwrap();
        assert_eq!(filter.max_transfer_value, Some(20_000_000));
        assert_eq!(filter.min_transfer_value, None);
        assert_eq!(filter.core.position.as_deref(), Some("dl"));
        assert_eq!(filter.core.max_age, Some(23));
        assert_eq!(filter.core.attributes.len(), 1);
        assert!(!filter.include_second_nationalities);
        let filter: PlayerFilterArgs =
            serde_json::from_value(json!({ "nation": "Sweden", "includeSecondNationalities": true })).unwrap();
        assert!(filter.include_second_nationalities);
        assert_eq!(filter.core.nation.as_deref(), Some("Sweden"));
        let filter: PlayerFilterArgs = serde_json::from_value(json!({ "madeByGame": true, "maxAge": 18 })).unwrap();
        assert_eq!(filter.core.made_by_game, Some(true));
        assert!(check_parameters("fm_search_players", &json!({ "filter": { "madeByGame": false } })).is_ok());
    }

    fn bound(key: &str) -> AttributeBound {
        AttributeBound { key: key.to_owned(), min: Some(15), max: None }
    }

    #[test]
    fn personality_bounds_are_taken_out_of_the_core_filter() {
        let mut bounds = vec![bound("finishing"), bound("professionalism"), bound("determination"), bound("ambition")];
        let personality = take_personality(&mut bounds, ATTRIBUTE_GROUPS, "players").unwrap();
        let keys = |b: &[AttributeBound]| b.iter().map(|b| b.key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&personality), ["professionalism", "ambition"]);
        assert_eq!(keys(&bounds), ["finishing", "determination"]);
    }

    #[test]
    fn unknown_attributes_are_refused_with_the_known_ones() {
        let mut bounds = vec![bound("pace"), bound("professionalsm")];
        let error = take_personality(&mut bounds, ATTRIBUTE_GROUPS, "players").unwrap_err();
        assert!(error.contains("\"professionalsm\""), "{error}");
        assert!(error.contains("finishing") && error.contains("professionalism"), "{error}");
        // A player attribute is not a staff one.
        let mut bounds = vec![bound("finishing")];
        assert!(take_personality(&mut bounds, STAFF_ATTRIBUTE_GROUPS, "staff").is_err());
    }

    #[test]
    fn unknown_parameters_are_refused_at_any_depth() {
        let ok = json!({ "query": "x", "filter": { "maxAge": 21, "attributes": [{ "key": "pace", "min": 15 }] } });
        assert!(check_parameters("fm_search_players", &ok).is_ok());
        let error = check_parameters("fm_search_players", &json!({ "filter": { "maxValue": 5 } })).unwrap_err();
        assert!(error.contains("filter.maxValue") && error.contains("maxTransferValue"), "{error}");
        let error = check_parameters("fm_search_players", &json!({ "sortBy": "age" })).unwrap_err();
        assert!(error.contains("sortBy") && error.contains("order"), "{error}");
        let error = check_parameters(
            "fm_search_staff",
            &json!({ "filter": { "attributes": [{ "key": "tactical", "least": 3 }] } }),
        )
        .unwrap_err();
        assert!(error.contains("filter.attributes[0].least"), "{error}");
        assert!(check_parameters("fm_status", &json!({})).is_ok());
    }

    #[test]
    fn codes_get_names_beside_them() {
        let mut details = json!({ "contract": {
            "squadStatus": 4, "contractType": 1,
            "clauses": [{ "kind": 0, "amount": 25_000_000 }, { "kind": 7 }],
            "concerns": [{ "kind": 2, "motive": 123 }],
        } });
        name_player_codes(&mut details);
        let contract = &details["contract"];
        assert_eq!(contract["squadStatus"], 4);
        assert_eq!(contract["squadStatusName"], "Squad player");
        assert_eq!(contract["contractTypeName"], "Full-time contract");
        assert_eq!(contract["clauses"][0]["name"], "Minimum fee release clause");
        assert_eq!(contract["clauses"][0]["amount"], 25_000_000);
        assert_eq!(contract["clauses"][1]["name"], Value::Null);
        assert_eq!(contract["concerns"][0]["kindName"], "Internal");
        assert_eq!(contract["concerns"][0]["motive"], 123);
        // A player without a contract is left as he is.
        let mut free = json!({ "contract": null });
        name_player_codes(&mut free);
        assert_eq!(free, json!({ "contract": null }));
    }

    #[test]
    fn attributes_become_plain_values() {
        let full = json!({ "attributes": {
            "finishing": { "raw": 90, "value": 18 }, "handling": { "raw": 5, "value": 1 },
        }, "name": "X" });
        let mut profile = full.clone();
        shorten_attributes(&mut profile, false, goalkeeping_attributes());
        assert_eq!(profile, json!({ "attributes": { "finishing": 18 }, "name": "X" }));
        let mut keeper = full.clone();
        shorten_attributes(&mut keeper, false, &[]);
        assert_eq!(keeper["attributes"], json!({ "finishing": 18, "handling": 1 }));
        let mut raw = full.clone();
        shorten_attributes(&mut raw, true, goalkeeping_attributes());
        assert_eq!(raw, full);
        assert!(goalkeeping_attributes().contains(&"reflexes") && !goalkeeping_attributes().contains(&"pace"));
    }

    #[test]
    fn numbers_as_text() {
        assert_eq!(parse_number("18"), Some(18));
        assert_eq!(parse_number(" 50,000,000 "), Some(50_000_000));
        assert_eq!(parse_number("1.6"), Some(2));
        assert_eq!(parse_number("-5"), Some(-5));
        assert_eq!(parse_number("Yes"), Some(1));
        assert_eq!(parse_number("false"), Some(0));
        assert_eq!(parse_number("eighteen"), None);
        assert_eq!(parse_number("NaN"), None);
    }

    #[test]
    fn dates_as_text() {
        assert_eq!(parse_date("2031-06-30"), Some(20310630));
        assert_eq!(parse_date("2031/6/30"), Some(20310630));
        assert_eq!(parse_date("2031-13-01"), None);
        assert_eq!(parse_date("30 June 2031"), None);
        assert_eq!(date_text(20310630), json!("2031-06-30"));
        assert_eq!(date_text(0), Value::Null);
    }
}
