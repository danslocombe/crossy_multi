// Everything about one run, as `key = value` lines (# starts a comment). Runs are deterministic, so a scenario's
// text is its own repro: `rollback_harness run file.scenario`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    // Every player is a bot (core's bot.rs), thinking from its own peer's predicted state.
    Bots,
    // Every player presses a random direction now and then (press_rate a tick): lots of pushing.
    Random,
    // Even player ids are bots, odd ones random.
    Mixed,
}

// A peer stops running (no updates, nothing received) for a while, then carries on where it was: a hitch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Freeze {
    pub peer : usize,
    pub at_ms : u32,
    pub len_ms : u32,
}

// A part of the game, as the coordinator's committed state goes through it: a join or leave can wait for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    // Back in the lobby after a game (the start state's lobby doesn't count: time from the start for that).
    Lobby,
    Warmup,
    Round,
    Cooldown,
    // The winner screen (EndWinner): the winner walks the lobby, the others wait.
    Winner,
    // Everyone else left mid-round (EndAllLeft).
    AllLeft,
    // The flies minigame (its countdown, game and results).
    Flies,
}

pub const PHASE_COUNT : usize = 7;
pub const PHASES : [Phase; PHASE_COUNT] = [Phase::Lobby, Phase::Warmup, Phase::Round, Phase::Cooldown, Phase::Winner, Phase::AllLeft, Phase::Flies];

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Lobby => "lobby",
            Phase::Warmup => "warmup",
            Phase::Round => "round",
            Phase::Cooldown => "cooldown",
            Phase::Winner => "winner",
            Phase::AllLeft => "all_left",
            Phase::Flies => "flies",
        }
    }

    pub fn parse(word : &str) -> Option<Phase> {
        for phase in PHASES {
            if phase.name() == word {
                return Some(phase);
            }
        }
        None
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

// A machine joining the session part way through (it isn't in the start state), or stopping dead (its game crashed,
// or it left without saying): the coordinator removes it after its disconnect timeout. At at_ms from the start, or
// with `after`, at_ms after the coordinator's committed state first gets to that phase (if it never does, it never
// happens: Report::missed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerEvent {
    pub peer : usize,
    pub at_ms : u32,
    pub after : Option<Phase>,
}

impl PeerEvent {
    fn parse(key : &str, value : &str) -> Result<Self, String> {
        let words : Vec<&str> = value.split_whitespace().collect();
        match words.len() {
            2 => Ok(Self { peer : parse(key, words[0])?, at_ms : parse(key, words[1])?, after : None }),
            3 => match Phase::parse(words[1]) {
                Some(phase) => Ok(Self { peer : parse(key, words[0])?, at_ms : parse(key, words[2])?, after : Some(phase) }),
                None => Err(format!("{}: expected a phase (lobby, warmup, round, cooldown, winner, all_left), got '{}'", key, words[1])),
            },
            _ => Err(format!("{}: expected 'peer at_ms' or 'peer phase ms_after', got '{}'", key, value)),
        }
    }

    fn to_text(&self) -> String {
        match self.after {
            Some(phase) => format!("{} {} {}", self.peer, phase.name(), self.at_ms),
            None => format!("{} {}", self.peer, self.at_ms),
        }
    }
}

// Every message sent in this time is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outage {
    pub at_ms : u32,
    pub len_ms : u32,
}

// Every message from one peer to another sent in this time is lost (the other way still works).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cut {
    pub from : usize,
    pub to : usize,
    pub at_ms : u32,
    pub len_ms : u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    pub name : String,
    // The map, and everything random about the network, the clocks and the random players.
    pub map_seed : u32,
    pub net_seed : u64,

    pub peers : usize,
    pub players_per_peer : usize,
    // How long the peers run, from the first one starting.
    pub seconds : u32,

    // One-way: each message takes delay_ms plus up to jitter_ms (so later ones can arrive first).
    pub delay_ms : u32,
    pub jitter_ms : u32,
    // Chances each message is lost, or arrives twice.
    pub loss : f64,
    pub duplicate : f64,
    pub outages : Vec<Outage>,
    pub cuts : Vec<Cut>,

    // Peer clocks run this many parts per million fast (even peers) or slow (odd ones).
    pub drift_ppm : i32,
    // Peer i starts i * start_spread_ms after peer 0.
    pub start_spread_ms : u32,
    pub freezes : Vec<Freeze>,

    // Peers that join part way through, and peers that stop for good. The coordinator (peer 0) does neither.
    pub joins : Vec<PeerEvent>,
    pub leaves : Vec<PeerEvent>,

    // SessionConfig.
    pub max_prediction : u32,
    pub input_delay : u32,
    pub time_sync : bool,
    pub disconnect_timeout_ms : u32,

    pub inputs : InputMode,
    pub press_rate : f64,

    // The game: start in the lobby, where every player has to board the raft (lobby_press in run.rs), instead of
    // going straight into a round; round wins to win the game (then the winner screen, then the lobby).
    pub lobby : bool,
    pub wins : u8,
    // In the lobby a press is a random direction this often instead of towards the raft (so players drown, and are
    // out of the game until they join again); a player on the raft presses a random direction this often a tick.
    pub lobby_wander : f64,
    pub raft_wander : f64,
    // A player not in the game (drowned, or turned away when it was full) asks to join again this long after it
    // last asked (0: never).
    pub rejoin_ms : u32,

    // Fails if a peer confirms fewer frames than this fraction of the updates the slowest peer ran.
    pub min_progress : f64,
}

impl Default for Scenario {
    fn default() -> Self {
        Self {
            name : "default".to_owned(),
            map_seed : 1,
            net_seed : 1,
            peers : 2,
            players_per_peer : 1,
            seconds : 30,
            delay_ms : 40,
            jitter_ms : 10,
            loss : 0.02,
            duplicate : 0.01,
            outages : Vec::new(),
            cuts : Vec::new(),
            drift_ppm : 0,
            start_spread_ms : 0,
            freezes : Vec::new(),
            joins : Vec::new(),
            leaves : Vec::new(),
            max_prediction : 8,
            input_delay : 0,
            time_sync : true,
            // The game's (SessionConfig::new).
            disconnect_timeout_ms : 5000,
            inputs : InputMode::Mixed,
            press_rate : 0.1,
            lobby : false,
            wins : 3,
            lobby_wander : 0.1,
            raft_wander : 0.0005,
            rejoin_ms : 0,
            min_progress : 0.5,
        }
    }
}

impl Scenario {
    // Applies `key = value` lines on top of what's there (blank lines and comments skipped).
    pub fn parse_into(&mut self, text : &str) -> Result<(), String> {
        for (i, raw) in text.lines().enumerate() {
            let line = match raw.find('#') {
                Some(at) => &raw[..at],
                None => raw,
            };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }

            match line.split_once('=') {
                Some((key, value)) => {
                    if let Err(e) = self.set(key.trim(), value.trim()) {
                        return Err(format!("line {}: {}", i + 1, e));
                    }
                }
                None => return Err(format!("line {}: expected key = value, got '{}'", i + 1, line)),
            }
        }
        self.validate()
    }

    pub fn set(&mut self, key : &str, value : &str) -> Result<(), String> {
        match key {
            "name" => self.name = value.to_owned(),
            "map_seed" => self.map_seed = parse(key, value)?,
            "net_seed" => self.net_seed = parse(key, value)?,
            "peers" => self.peers = parse(key, value)?,
            "players_per_peer" => self.players_per_peer = parse(key, value)?,
            "seconds" => self.seconds = parse(key, value)?,
            "delay_ms" => self.delay_ms = parse(key, value)?,
            "jitter_ms" => self.jitter_ms = parse(key, value)?,
            "loss" => self.loss = parse(key, value)?,
            "duplicate" => self.duplicate = parse(key, value)?,
            "outage" => {
                let numbers = parse_list(key, value, 2)?;
                self.outages.push(Outage { at_ms : numbers[0], len_ms : numbers[1] });
            }
            "cut" => {
                let numbers = parse_list(key, value, 4)?;
                self.cuts.push(Cut { from : numbers[0] as usize, to : numbers[1] as usize, at_ms : numbers[2], len_ms : numbers[3] });
            }
            "drift_ppm" => self.drift_ppm = parse(key, value)?,
            "start_spread_ms" => self.start_spread_ms = parse(key, value)?,
            "freeze" => {
                let numbers = parse_list(key, value, 3)?;
                self.freezes.push(Freeze { peer : numbers[0] as usize, at_ms : numbers[1], len_ms : numbers[2] });
            }
            "join" => self.joins.push(PeerEvent::parse(key, value)?),
            "leave" => self.leaves.push(PeerEvent::parse(key, value)?),
            "disconnect_timeout_ms" => self.disconnect_timeout_ms = parse(key, value)?,
            "max_prediction" => self.max_prediction = parse(key, value)?,
            "input_delay" => self.input_delay = parse(key, value)?,
            "time_sync" => self.time_sync = parse(key, value)?,
            "inputs" => {
                self.inputs = match value {
                    "bots" => InputMode::Bots,
                    "random" => InputMode::Random,
                    "mixed" => InputMode::Mixed,
                    _ => return Err(format!("inputs: expected bots, random or mixed, got '{}'", value)),
                };
            }
            "press_rate" => self.press_rate = parse(key, value)?,
            "lobby" => self.lobby = parse(key, value)?,
            "wins" => self.wins = parse(key, value)?,
            "lobby_wander" => self.lobby_wander = parse(key, value)?,
            "raft_wander" => self.raft_wander = parse(key, value)?,
            "rejoin_ms" => self.rejoin_ms = parse(key, value)?,
            "min_progress" => self.min_progress = parse(key, value)?,
            _ => return Err(format!("unknown key '{}'", key)),
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        let players = self.peers * self.players_per_peer;
        if self.peers < 1 || self.peers > crossy_rollback::MAX_PEERS {
            return Err(format!("peers must be 1 to {}", crossy_rollback::MAX_PEERS));
        }
        if self.players_per_peer < 1 || self.players_per_peer > crossy_rollback::MAX_LOCAL_PLAYERS {
            return Err(format!("players_per_peer must be 1 to {}", crossy_rollback::MAX_LOCAL_PLAYERS));
        }
        // More players than the game takes (MAX_PLAYERS) is allowed: the joins past it are turned away.
        if self.wins < 1 {
            return Err("wins must be at least 1".to_owned());
        }
        if players < 2 {
            return Err("needs at least 2 players for rounds to be won".to_owned());
        }
        for i in 0..self.joins.len() {
            let join = self.joins[i];
            if join.peer == 0 || join.peer >= self.peers {
                return Err(format!("join: peer {} can't join (peer 0, the coordinator, starts the session)", join.peer));
            }
            for j in 0..i {
                if self.joins[j].peer == join.peer {
                    return Err(format!("join: peer {} joins twice", join.peer));
                }
            }
        }
        for i in 0..self.leaves.len() {
            let leave = self.leaves[i];
            if leave.peer == 0 || leave.peer >= self.peers {
                return Err(format!("leave: peer {} can't leave (peer 0, the coordinator, ends the session if it goes)", leave.peer));
            }
            for j in 0..i {
                if self.leaves[j].peer == leave.peer {
                    return Err(format!("leave: peer {} leaves twice", leave.peer));
                }
            }
            if let Some(join) = self.join_event(leave.peer) {
                if join.after.is_none() && leave.after.is_none() && leave.at_ms <= join.at_ms {
                    return Err(format!("leave: peer {} leaves before it joins", leave.peer));
                }
            }
        }
        for cut in self.cuts.iter() {
            if cut.from >= self.peers || cut.to >= self.peers || cut.from == cut.to {
                return Err(format!("cut: no link from peer {} to peer {}", cut.from, cut.to));
            }
        }
        for freeze in self.freezes.iter() {
            if freeze.peer >= self.peers {
                return Err(format!("freeze: no peer {}", freeze.peer));
            }
        }
        if self.max_prediction < 1 || self.max_prediction > 30 {
            return Err("max_prediction must be 1 to 30".to_owned());
        }
        Ok(())
    }

    // As `key = value` lines that parse_into reads back.
    pub fn to_text(&self) -> String {
        let inputs = match self.inputs {
            InputMode::Bots => "bots",
            InputMode::Random => "random",
            InputMode::Mixed => "mixed",
        };

        let mut text = String::new();
        text.push_str(&format!("name = {}\n", self.name));
        text.push_str(&format!("map_seed = {}\n", self.map_seed));
        text.push_str(&format!("net_seed = {}\n", self.net_seed));
        text.push_str(&format!("peers = {}\n", self.peers));
        text.push_str(&format!("players_per_peer = {}\n", self.players_per_peer));
        text.push_str(&format!("seconds = {}\n", self.seconds));
        text.push_str(&format!("delay_ms = {}\n", self.delay_ms));
        text.push_str(&format!("jitter_ms = {}\n", self.jitter_ms));
        text.push_str(&format!("loss = {}\n", self.loss));
        text.push_str(&format!("duplicate = {}\n", self.duplicate));
        for outage in self.outages.iter() {
            text.push_str(&format!("outage = {} {}\n", outage.at_ms, outage.len_ms));
        }
        for cut in self.cuts.iter() {
            text.push_str(&format!("cut = {} {} {} {}\n", cut.from, cut.to, cut.at_ms, cut.len_ms));
        }
        text.push_str(&format!("drift_ppm = {}\n", self.drift_ppm));
        text.push_str(&format!("start_spread_ms = {}\n", self.start_spread_ms));
        for freeze in self.freezes.iter() {
            text.push_str(&format!("freeze = {} {} {}\n", freeze.peer, freeze.at_ms, freeze.len_ms));
        }
        for join in self.joins.iter() {
            text.push_str(&format!("join = {}\n", join.to_text()));
        }
        for leave in self.leaves.iter() {
            text.push_str(&format!("leave = {}\n", leave.to_text()));
        }
        text.push_str(&format!("max_prediction = {}\n", self.max_prediction));
        text.push_str(&format!("input_delay = {}\n", self.input_delay));
        text.push_str(&format!("time_sync = {}\n", self.time_sync));
        text.push_str(&format!("disconnect_timeout_ms = {}\n", self.disconnect_timeout_ms));
        text.push_str(&format!("inputs = {}\n", inputs));
        text.push_str(&format!("press_rate = {}\n", self.press_rate));
        text.push_str(&format!("lobby = {}\n", self.lobby));
        text.push_str(&format!("wins = {}\n", self.wins));
        text.push_str(&format!("lobby_wander = {}\n", self.lobby_wander));
        text.push_str(&format!("raft_wander = {}\n", self.raft_wander));
        text.push_str(&format!("rejoin_ms = {}\n", self.rejoin_ms));
        text.push_str(&format!("min_progress = {}\n", self.min_progress));
        text
    }

    // A machine not in the start state: it joins (at some point, maybe never).
    pub fn join_event(&self, peer : usize) -> Option<PeerEvent> {
        for join in self.joins.iter() {
            if join.peer == peer {
                return Some(*join);
            }
        }
        None
    }

    pub fn leave_event(&self, peer : usize) -> Option<PeerEvent> {
        for leave in self.leaves.iter() {
            if leave.peer == peer {
                return Some(*leave);
            }
        }
        None
    }

    // The keys that differ from the defaults, on one line.
    pub fn summary(&self) -> String {
        let defaults = Scenario::default().to_text();
        let mut parts = Vec::new();
        for line in self.to_text().lines() {
            if line.starts_with("name =") {
                continue;
            }
            let mut is_default = false;
            for default_line in defaults.lines() {
                if default_line == line {
                    is_default = true;
                }
            }
            if !is_default {
                parts.push(line.replace(" = ", "="));
            }
        }
        parts.join(" ")
    }
}

fn parse<T : std::str::FromStr>(key : &str, value : &str) -> Result<T, String> {
    match value.parse::<T>() {
        Ok(x) => Ok(x),
        Err(_) => Err(format!("{}: can't read '{}'", key, value)),
    }
}

fn parse_list(key : &str, value : &str, count : usize) -> Result<Vec<u32>, String> {
    let mut numbers = Vec::new();
    for word in value.split_whitespace() {
        numbers.push(parse::<u32>(key, word)?);
    }
    if numbers.len() != count {
        return Err(format!("{}: expected {} numbers, got '{}'", key, count, value));
    }
    Ok(numbers)
}
