//! The command line's definition: every command, flag and help text. The
//! `schema` command will be generated from this same definition (ADR-0003
//! §5), so help and schema cannot disagree.

use clap::{Args, Parser, Subcommand, ValueEnum};
use spinstack::Timestamp;
use spinstack::ids::{ClassToken, RideId, WorkoutId};

use crate::config::StoreKind;

/// Peloton from the command line, for AI agents and people.
#[derive(Debug, Parser)]
#[command(
    name = "spinstack",
    version,
    long_about = "Peloton from the command line, for AI agents and people.\n\n\
        Output is JSON when piped and a table at a terminal. Every failure \
        prints one JSON object on stderr and exits with a fixed code:\n  \
        0 ok · 1 internal · 2 invalid input · 3 login required (ask the user) · \
        4 login cooling down · 5 rate limited · 6 not found · 7 write not allowed · \
        8 write not reflected or refused · 9 Peloton or network · 10 Peloton changed its responses\n\n\
        Nothing prompts, except `auth login` at a terminal: a human logs in once, \
        then every command runs unattended.\n\n\
        Not affiliated with Peloton Interactive, Inc.",
    after_help = "Examples:\n  \
        spinstack auth status\n  \
        spinstack workouts list --limit 5\n  \
        spinstack workouts list --fields id,start_time,ride.title\n  \
        spinstack classes search --discipline cycling --duration 30 --instructor \"Name\"\n  \
        spinstack schema   # every command, flag and field, as JSON\n\n\
        `spinstack <command> --help` describes each command.",
    disable_help_subcommand = true
)]
pub(crate) struct Cli {
    #[command(flatten)]
    pub(crate) global: Global,
    #[command(subcommand)]
    pub(crate) command: Command,
}

/// Flags every command takes.
#[derive(Debug, Args)]
pub(crate) struct Global {
    /// Output format. Default: json when stdout is not a terminal, table
    /// when it is.
    #[arg(long, global = true, value_enum, value_name = "FORMAT")]
    pub(crate) format: Option<Format>,

    /// Fields to print, comma-separated; dotted paths reach inside
    /// (`ride.title`), and apply to each element of a list
    /// (`segments.name`). `all` prints every field. Default: a short set
    /// per command, listed by `spinstack schema`. An unknown name is an
    /// error listing the valid ones.
    #[arg(long, global = true, value_name = "FIELDS")]
    pub(crate) fields: Option<String>,

    /// Skip the local cache for this command (and store the fresh result).
    /// Results from the cache carry `cached_at`.
    #[arg(long, global = true)]
    pub(crate) fresh: bool,

    /// Refuse every write (exit 7), for an agent meant only to look. Also
    /// set by `"read_only": true` in the settings file.
    #[arg(long, global = true)]
    pub(crate) read_only: bool,
}

/// Every write takes this.
#[derive(Debug, Clone, Args)]
pub(crate) struct WriteFlags {
    /// Show what would change, from a fresh read, without changing
    /// anything.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

/// When a write takes effect: an ISO 8601 time, local (`--tz`) or with
/// an offset.
#[derive(Debug, Clone, Args)]
pub(crate) struct When {
    /// The start time: `2026-12-14T07:00` (local, see --tz) or
    /// `2026-12-14T07:00:00-05:00`. Must be in the future.
    #[arg(long, value_name = "TIME")]
    pub(crate) at: String,
    /// The time zone of a local --at, e.g. America/Toronto. Default: this
    /// machine's.
    #[arg(long, value_name = "ZONE")]
    pub(crate) tz: Option<String>,
}

/// Paging for list commands.
#[derive(Debug, Clone, Args)]
pub(crate) struct Paging {
    /// Items per page.
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=100))]
    pub(crate) limit: u32,

    /// Which page, from 0. A list that has more says which flags fetch
    /// the next page (`"next"` in JSON).
    #[arg(long, default_value_t = 0)]
    pub(crate) page: u32,

    /// Every item, every page (ignores --limit and --page).
    #[arg(long)]
    pub(crate) all: bool,
}

impl Paging {
    /// The flags that fetch the page after this one.
    pub(crate) fn next_flags(&self) -> String {
        let next = self.page.saturating_add(1);
        if self.limit == 10 {
            format!("--page {next}")
        } else {
            format!("--page {next} --limit {}", self.limit)
        }
    }
}

/// How results are printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Format {
    /// One compact JSON value.
    Json,
    /// One JSON value per line; a list prints one item per line.
    Ndjson,
    /// Aligned text for people.
    Table,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Log in, check the login, log out.
    #[command(long_about = "Log in, check the login, log out.\n\n\
            `auth login` is the one step a human does. Afterwards every command \
            renews its tokens by itself, and on macOS logs in again by itself \
            with the password kept in the Keychain.")]
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },

    /// Your profile: user id and username.
    #[command(after_help = "Example:\n  spinstack me")]
    Me,

    /// Streaks, workout counts and achievement counts; personal records
    /// with --fields.
    #[command(after_help = "Examples:\n  \
        spinstack overview\n  \
        spinstack overview --fields personal_records.name,personal_records.records.name,personal_records.records.value")]
    Overview,

    /// Achievements by category, with how often you earned each.
    #[command(after_help = "Example:\n  spinstack achievements --all")]
    Achievements(#[command(flatten)] Paging),

    /// Your workouts: list, one in full, its performance graph.
    Workouts {
        #[command(subcommand)]
        command: WorkoutsCommand,
    },

    /// The class library: search, one class, filters, categories.
    Classes {
        #[command(subcommand)]
        command: ClassesCommand,
    },

    /// The library's instructors.
    Instructors {
        #[command(subcommand)]
        command: InstructorsCommand,
    },

    /// The library's class types, disciplines, equipment, levels and
    /// locales. Large: pick with --fields.
    #[command(after_help = "Examples:\n  \
        spinstack library\n  \
        spinstack library --fields class_types.id,class_types.name,class_types.fitness_discipline")]
    Library,

    /// Bookmark classes, or remove bookmarks. [writes]
    Bookmarks {
        #[command(subcommand)]
        command: BookmarksCommand,
    },

    /// Your Stack: the classes queued to play next. Show it, or change it
    /// [writes].
    Stack {
        #[command(subcommand)]
        command: StackCommand,
    },

    /// Your calendar of scheduled classes. List it, or change it
    /// [writes].
    Schedule {
        #[command(subcommand)]
        command: ScheduleCommand,
    },

    /// The local cache: what it holds, and emptying it.
    #[command(long_about = "The local cache of results, which saves requests \
        across commands. Kept: library metadata, instructors, filters and \
        categories for 24 hours; class searches and details for 1 hour \
        (dropped by bookmark writes); profile, overview, achievements and \
        the workouts list for 5 minutes; finished workouts and their graphs \
        until evicted. The Stack and the schedule are never cached. Holds \
        your own data, never a token or password; readable only by you.")]
    Cache {
        #[command(subcommand)]
        command: CacheCommand,
    },

    /// Every command, flag, default field and exit code, as JSON: learn the
    /// whole tool in one call.
    #[command(after_help = "Example:\n  spinstack schema")]
    Schema,
}

#[derive(Debug, Subcommand)]
pub(crate) enum CacheCommand {
    /// Where the cache is, how big, and what it holds.
    #[command(after_help = "Example:\n  spinstack cache status")]
    Status,
    /// Empty the cache (every account's). Changes nothing on Peloton.
    #[command(after_help = "Example:\n  spinstack cache clear")]
    Clear,
}

#[derive(Debug, Subcommand)]
pub(crate) enum WorkoutsCommand {
    /// Your workouts, newest first.
    #[command(after_help = "Examples:\n  \
        spinstack workouts list --limit 5\n  \
        spinstack workouts list --all --fields id,start_time,fitness_discipline")]
    List(#[command(flatten)] Paging),

    /// One of your workouts, with its class and instructor.
    #[command(after_help = "Example:\n  spinstack workouts get <workout id>")]
    Get {
        /// The workout's id, as `workouts list` prints it.
        id: WorkoutId,
    },

    /// A workout's performance graph: summaries, averages, segments and
    /// per-metric averages and maxima. Per-sample series only with
    /// --samples (they are large).
    #[command(after_help = "Examples:\n  \
        spinstack workouts graph <workout id>\n  \
        spinstack workouts graph <workout id> --samples --every 60\n  \
        spinstack workouts graph <workout id> --fields target_metrics_performance_data")]
    Graph {
        /// The workout's id, as `workouts list` prints it.
        id: WorkoutId,
        /// Include each metric's samples and their times.
        #[arg(long)]
        samples: bool,
        /// Seconds between samples.
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..))]
        every: u32,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ClassesCommand {
    /// Search the class library, newest first unless --sort.
    #[command(after_help = "Examples:\n  \
        spinstack classes search --discipline cycling --duration 30\n  \
        spinstack classes search --discipline strength --instructor \"Name\" --sort popularity\n  \
        spinstack classes search --discipline cycling --bookmarked --all")]
    Search(SearchArgs),

    /// One class in full: description, class types, instructor cues.
    #[command(after_help = "Example:\n  spinstack classes get <ride id>")]
    Get {
        /// The class: a ride id, or a class token.
        #[arg(value_parser = parse_class)]
        class: RideId,
    },

    /// The filters and sorts the library offers for a discipline, with
    /// their values (--fields filters.values).
    #[command(after_help = "Examples:\n  \
        spinstack classes filters --discipline cycling\n  \
        spinstack classes filters --discipline cycling --fields filters.name,filters.values.display_name")]
    Filters {
        /// The discipline, e.g. cycling, strength, yoga.
        #[arg(long, value_name = "DISCIPLINE")]
        discipline: String,
    },

    /// The library's browse categories.
    #[command(after_help = "Example:\n  spinstack classes categories --all")]
    Categories(#[command(flatten)] Paging),
}

/// How class search results are ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Sort {
    /// When the class first aired.
    AirTime,
    /// Difficulty.
    Difficulty,
    /// How many members have taken it.
    Popularity,
    /// Rating.
    TopRated,
    /// What is popular now.
    Trending,
}

#[derive(Debug, Args)]
pub(crate) struct SearchArgs {
    /// The discipline, e.g. cycling, strength, yoga, running.
    #[arg(long, value_name = "DISCIPLINE")]
    pub(crate) discipline: String,
    /// Class length in minutes, e.g. 20, 30, 45.
    #[arg(long, value_name = "MINUTES", value_parser = clap::value_parser!(u64).range(1..=240))]
    pub(crate) duration: Option<u64>,
    /// An instructor's id, or name (exact, or a unique part of it).
    #[arg(long, value_name = "ID_OR_NAME")]
    pub(crate) instructor: Option<String>,
    /// A class type id (`spinstack library --fields class_types`).
    #[arg(long, value_name = "ID")]
    pub(crate) class_type: Option<String>,
    /// Only classes you bookmarked.
    #[arg(long)]
    pub(crate) bookmarked: bool,
    /// Order of the results.
    #[arg(long, value_enum, default_value = "air-time")]
    pub(crate) sort: Sort,
    /// Lowest first, instead of highest (or newest) first.
    #[arg(long)]
    pub(crate) ascending: bool,
    #[command(flatten)]
    pub(crate) paging: Paging,
}

#[derive(Debug, Subcommand)]
pub(crate) enum InstructorsCommand {
    /// The library's instructors.
    #[command(after_help = "Examples:\n  \
        spinstack instructors list --all\n  \
        spinstack instructors list --discipline cycling --all --fields id,name")]
    List {
        /// Only instructors who teach this discipline.
        #[arg(long, value_name = "DISCIPLINE")]
        discipline: Option<String>,
        #[command(flatten)]
        paging: Paging,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum BookmarksCommand {
    /// [writes] Bookmark a class.
    #[command(
        long_about = "WRITES TO YOUR PELOTON ACCOUNT: bookmarks the class.\n\n\
            Checked by reading the class back. --dry-run shows the change without \
            making it. Undo: `spinstack bookmarks remove <class>`.",
        after_help = "Examples:\n  \
            spinstack bookmarks add <ride id> --dry-run\n  \
            spinstack bookmarks add <ride id>"
    )]
    Add {
        /// The class: a ride id, or a class token.
        #[arg(value_parser = parse_class)]
        class: RideId,
        #[command(flatten)]
        flags: WriteFlags,
    },

    /// [writes] Remove a class's bookmark.
    #[command(
        long_about = "WRITES TO YOUR PELOTON ACCOUNT: removes the class's bookmark.\n\n\
            Checked by reading the class back. --dry-run shows the change without \
            making it. Undo: `spinstack bookmarks add <class>`.",
        after_help = "Example:\n  spinstack bookmarks remove <ride id>"
    )]
    Remove {
        /// The class: a ride id, or a class token.
        #[arg(value_parser = parse_class)]
        class: RideId,
        #[command(flatten)]
        flags: WriteFlags,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum StackCommand {
    /// The classes in your Stack, in play order.
    #[command(after_help = "Examples:\n  \
        spinstack stack show\n  \
        spinstack stack show --details   # titles and instructors: one request per class\n  \
        spinstack stack show --format json > before.json   # to restore later with `stack set --from`")]
    Show {
        /// Each class's title, length and instructor (one request per class).
        #[arg(long)]
        details: bool,
    },

    /// [writes] Add a class to the end of your Stack.
    #[command(
        long_about = "WRITES TO YOUR PELOTON ACCOUNT: adds the class to the end of \
            your Stack; the classes already there stay, in order.\n\n\
            Checked by reading the Stack back. --dry-run shows the Stack it would \
            leave. Undo: the output's `undo`, a `stack set` back to the Stack before.",
        after_help = "Examples:\n  \
            spinstack stack add <ride id> --dry-run\n  \
            spinstack stack add <ride id>"
    )]
    Add {
        /// The class: a ride id, or a class token.
        #[arg(value_parser = parse_class)]
        class: RideId,
        #[command(flatten)]
        flags: WriteFlags,
    },

    /// [writes] Remove a class from your Stack (its first occurrence).
    #[command(
        long_about = "WRITES TO YOUR PELOTON ACCOUNT: removes the class from your \
            Stack (its first occurrence); the others stay, in order. A class not in \
            the Stack is not_found (exit 6).\n\n\
            Checked by reading the Stack back. --dry-run shows the Stack it would \
            leave. Undo: the output's `undo`, a `stack set` back to the Stack before.",
        after_help = "Example:\n  spinstack stack remove <ride id>"
    )]
    Remove {
        /// The class: a ride id, or a class token.
        #[arg(value_parser = parse_class)]
        class: RideId,
        #[command(flatten)]
        flags: WriteFlags,
    },

    /// [writes] Replace your whole Stack with these classes, in this order.
    #[command(
        long_about = "WRITES TO YOUR PELOTON ACCOUNT: REPLACES YOUR WHOLE STACK with \
            the classes given, in that order. Needs --yes (or --dry-run).\n\n\
            Classes come as arguments, or --from a file: the JSON of `stack show` \
            (or a write's output `before`), or a JSON list of ride ids; `-` reads \
            stdin. Checked by reading the Stack back, order included. Undo: the \
            output's `undo`, a `stack set` back to the Stack before.",
        after_help = "Examples:\n  \
            spinstack stack set <ride id> <ride id> --dry-run\n  \
            spinstack stack set <ride id> <ride id> --yes\n  \
            spinstack stack set --from before.json --yes"
    )]
    Set {
        /// The classes, first to play first: ride ids or class tokens.
        #[arg(value_parser = parse_class, required_unless_present = "from")]
        classes: Vec<RideId>,
        /// Read the classes from this JSON file (`-` for stdin) instead.
        #[arg(long, value_name = "FILE", conflicts_with = "classes")]
        from: Option<String>,
        /// Confirm replacing the whole Stack.
        #[arg(long)]
        yes: bool,
        #[command(flatten)]
        flags: WriteFlags,
    },

    /// [writes] Empty your Stack.
    #[command(
        long_about = "WRITES TO YOUR PELOTON ACCOUNT: EMPTIES YOUR STACK. Needs --yes \
            (or --dry-run).\n\n\
            Checked by reading the Stack back. Undo: the output's `undo`, a \
            `stack set` back to the Stack before.",
        after_help = "Examples:\n  \
            spinstack stack clear --dry-run\n  \
            spinstack stack clear --yes"
    )]
    Clear {
        /// Confirm emptying the Stack.
        #[arg(long)]
        yes: bool,
        #[command(flatten)]
        flags: WriteFlags,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ScheduleCommand {
    /// Classes on your calendar, from now for 7 days unless given.
    #[command(after_help = "Examples:\n  \
        spinstack schedule list\n  \
        spinstack schedule list --days 30\n  \
        spinstack schedule list --from 2026-12-14T00:00:00Z --to 2026-12-21T00:00:00Z")]
    List {
        /// Start of the window: an ISO 8601 time with an offset. Default:
        /// now.
        #[arg(long, value_name = "TIME")]
        from: Option<Timestamp>,
        /// End of the window: an ISO 8601 time with an offset. Default:
        /// --days after --from.
        #[arg(long, value_name = "TIME", conflicts_with = "days")]
        to: Option<Timestamp>,
        /// Length of the window in days.
        #[arg(long, default_value_t = 7, value_parser = clap::value_parser!(u32).range(1..=366))]
        days: u32,
        #[command(flatten)]
        paging: Paging,
    },

    /// One calendar entry, by its id.
    #[command(after_help = "Example:\n  spinstack schedule get <entry id>")]
    Get {
        /// The entry's id, as `schedule list` prints it.
        id: String,
    },

    /// [writes] Put a class on your calendar.
    #[command(
        long_about = "WRITES TO YOUR PELOTON ACCOUNT: puts the class on your \
            calendar at --at.\n\n\
            Checked by reading the calendar back at that time, to the second. \
            --dry-run shows the entry without making it. Undo: \
            `spinstack schedule remove <new entry id>` (the output's `undo`).",
        after_help = "Examples:\n  \
            spinstack schedule add <ride id> --at 2026-12-14T07:00 --dry-run\n  \
            spinstack schedule add <ride id> --at 2026-12-14T07:00 --tz America/Toronto"
    )]
    Add {
        /// The class: a ride id, or a class token.
        #[arg(value_parser = parse_class)]
        class: RideId,
        #[command(flatten)]
        when: When,
        #[command(flatten)]
        flags: WriteFlags,
    },

    /// [writes] Move a calendar entry to another time; it gets a new id.
    #[command(
        long_about = "WRITES TO YOUR PELOTON ACCOUNT: moves the calendar entry to \
            --at. Peloton gives the moved entry a NEW ID; the old one stops \
            existing.\n\n\
            Checked by reading the calendar back: the new entry at that time, the \
            old one gone. --dry-run shows the move without making it. Undo: the \
            output's `undo`, a move back to the old time.",
        after_help = "Examples:\n  \
            spinstack schedule move <entry id> --at 2026-12-15T07:00 --dry-run\n  \
            spinstack schedule move <entry id> --at 2026-12-15T07:00"
    )]
    Move {
        /// The entry's id, as `schedule list` prints it.
        id: String,
        #[command(flatten)]
        when: When,
        #[command(flatten)]
        flags: WriteFlags,
    },

    /// [writes] Take an entry off your calendar.
    #[command(
        long_about = "WRITES TO YOUR PELOTON ACCOUNT: removes the calendar entry.\n\n\
            Checked by reading the calendar back. --dry-run shows the entry it \
            would remove. Undo: the output's `undo`, adding the class back at its \
            time (as a new entry).",
        after_help = "Examples:\n  \
            spinstack schedule remove <entry id> --dry-run\n  \
            spinstack schedule remove <entry id>"
    )]
    Remove {
        /// The entry's id, as `schedule list` prints it.
        id: String,
        #[command(flatten)]
        flags: WriteFlags,
    },
}

/// A class named by ride id or class token.
pub(crate) fn parse_class(text: &str) -> Result<RideId, String> {
    if let Ok(ride) = text.parse::<RideId>() {
        return Ok(ride);
    }
    text.parse::<ClassToken>()
        .map(|token| token.ride_id().clone())
        .map_err(|_| "not a ride id (32 hex characters) or a class token".to_owned())
}

#[derive(Debug, Subcommand)]
pub(crate) enum AuthCommand {
    /// Log in with your Peloton password (a human step).
    #[command(
        long_about = "Log in with your Peloton password. A human step: run it \
            yourself, not from an agent.\n\n\
            The password is read from the terminal without echo, or from stdin \
            with --password-stdin; never from an argument or the environment. \
            With the Keychain store (macOS, not over ssh) it is kept in the \
            Keychain (unless --no-remember) so later commands can log in again \
            unattended. With the encrypted store (over ssh, Linux) it is kept \
            only with --remember, sealed beside the tokens under the same key; \
            without it, you run `auth login` again when the login expires. A \
            password Peloton refuses is never kept.\n\n\
            Settings given here (username, client id, user agent, store) are \
            remembered for later commands.\n\n\
            The client id and User-Agent are found once in a browser: \
            https://github.com/hexbinary/spinstack/blob/main/docs/credentials.md",
        after_help = "Examples:\n  \
            spinstack auth login --username you@example.com \\\n      \
            --client-id <id> --user-agent \"<your browser's User-Agent>\"\n  \
            security find-generic-password -s my-peloton -w | spinstack auth login --password-stdin\n  \
            spinstack auth login --store encrypted --remember   # unattended re-login without the Keychain"
    )]
    Login(LoginArgs),

    /// Show whether the login is usable, without printing any secret.
    #[command(
        long_about = "Show whether the login is usable: the store, when the \
            access token expires, whether unattended re-login is possible, and \
            any login cooldown. Never prints a token or the password.\n\n\
            Reads only local state unless --check is given.",
        after_help = "Examples:\n  \
            spinstack auth status\n  \
            spinstack auth status --check   # one request to Peloton, renewing tokens if needed"
    )]
    Status(StatusArgs),

    /// Remove the saved tokens, password and cache from this machine.
    #[command(
        long_about = "Remove the saved tokens, the remembered password and this \
            account's cache from this machine. Changes nothing on your Peloton account. The \
            settings (username, client id, user agent) stay unless --forget.",
        after_help = "Examples:\n  \
            spinstack auth logout\n  \
            spinstack auth logout --forget   # also remove the settings"
    )]
    Logout(LogoutArgs),
}

#[derive(Debug, Args)]
pub(crate) struct LoginArgs {
    /// Your Peloton username or email. Needed the first time; remembered.
    #[arg(long, value_name = "NAME")]
    pub(crate) username: Option<String>,

    /// The OAuth client id of Peloton's web app. spinstack does not ship it
    /// (docs/credentials.md says where to find it). Needed the first time;
    /// remembered.
    #[arg(
        long,
        value_name = "ID",
        env = "SPINSTACK_CLIENT_ID",
        hide_env_values = true
    )]
    pub(crate) client_id: Option<String>,

    /// Your browser's User-Agent, sent to Peloton (docs/credentials.md).
    /// Needed the first time; remembered.
    #[arg(
        long,
        value_name = "UA",
        env = "SPINSTACK_USER_AGENT",
        hide_env_values = true
    )]
    pub(crate) user_agent: Option<String>,

    /// An `Auth0-Client` header value, if Peloton requires one. Remembered.
    #[arg(
        long,
        value_name = "VALUE",
        env = "SPINSTACK_AUTH0_CLIENT",
        hide_env_values = true
    )]
    pub(crate) auth0_client: Option<String>,

    /// Where tokens are kept. Default: keychain on macOS, encrypted over
    /// ssh and elsewhere. Remembered.
    #[arg(long, value_enum, value_name = "STORE")]
    pub(crate) store: Option<StoreKind>,

    /// Read the password from stdin instead of asking at the terminal.
    #[arg(long)]
    pub(crate) password_stdin: bool,

    /// Keychain store: do not keep the password, so no unattended
    /// re-login. (The Keychain keeps it by default.)
    #[arg(long, conflicts_with = "remember")]
    pub(crate) no_remember: bool,

    /// Encrypted store: keep the password, sealed beside the tokens under
    /// the same key, for unattended re-login. Anyone who can read the key
    /// file can read it. Kept only if Peloton accepts this login.
    #[arg(long)]
    pub(crate) remember: bool,
}

#[derive(Debug, Args)]
pub(crate) struct StatusArgs {
    /// Also ask Peloton (one request), renewing the tokens if needed.
    #[arg(long)]
    pub(crate) check: bool,
}

#[derive(Debug, Args)]
pub(crate) struct LogoutArgs {
    /// Also remove the remembered settings.
    #[arg(long)]
    pub(crate) forget: bool,
}
