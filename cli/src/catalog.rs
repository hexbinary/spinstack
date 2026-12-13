//! Each command's default fields: short enough for an agent's context,
//! enough to act on. `--fields` picks others; `schema` lists these.

pub(crate) const ME: &[&str] = &["id", "username"];
pub(crate) const OVERVIEW: &[&str] = &[
    "streaks",
    "workout_counts.total_workouts",
    "workout_counts.workouts.name",
    "workout_counts.workouts.count",
    "achievement_counts.total_count",
];
pub(crate) const ACHIEVEMENTS: &[&str] = &[
    "slug",
    "name",
    "achievements.template.name",
    "achievements.count",
];
pub(crate) const WORKOUT_LIST: &[&str] = &[
    "id",
    "start_time",
    "fitness_discipline",
    "status",
    "ride.title",
    "ride.duration",
    "ride.instructor.name",
    "total_work",
    "calories",
];
pub(crate) const WORKOUT: &[&str] = &[
    "id",
    "start_time",
    "end_time",
    "fitness_discipline",
    "status",
    "ride.id",
    "ride.title",
    "ride.duration",
    "ride.instructor.name",
    "total_work",
    "calories",
    "is_total_work_personal_record",
];
pub(crate) const GRAPH: &[&str] = &[
    "duration",
    "summaries",
    "average_summaries",
    "segments",
    "metrics.slug",
    "metrics.display_unit",
    "metrics.average_value",
    "metrics.max_value",
];
/// Added to [`GRAPH`] by `--samples`.
pub(crate) const GRAPH_SAMPLES: &[&str] = &["metrics.values", "seconds_since_pedaling_start"];
pub(crate) const CLASS_LIST: &[&str] = &[
    "id",
    "title",
    "duration",
    "instructor.name",
    "original_air_time",
    "difficulty_estimate",
    "is_favorite",
];
pub(crate) const CLASS: &[&str] = &[
    "ride.id",
    "ride.title",
    "ride.description",
    "ride.fitness_discipline",
    "ride.duration",
    "ride.instructor.name",
    "ride.original_air_time",
    "ride.difficulty_estimate",
    "ride.is_favorite",
    "class_types.name",
    "is_power_zone_class",
];
pub(crate) const FILTERS: &[&str] = &["filters.name", "filters.display_name", "sorts.slug"];
pub(crate) const CATEGORIES: &[&str] = &["id", "slug", "name"];
pub(crate) const INSTRUCTORS: &[&str] = &["id", "name", "fitness_disciplines"];
pub(crate) const LIBRARY: &[&str] = &[
    "fitness_disciplines",
    "difficulty_levels",
    "equipment.name",
    "locales",
];
pub(crate) const STACK: &[&str] = &["position", "ride_id"];
/// `stack show --details`.
pub(crate) const STACK_DETAILS: &[&str] = &[
    "position",
    "ride_id",
    "title",
    "duration",
    "instructor.name",
];
pub(crate) const SCHEDULE: &[&str] = &[
    "id",
    "scheduled_start_time",
    "scheduled_end_time",
    "ride_id",
    "schedule_source",
];

/// The defaults by command, for `schema`.
pub(crate) const BY_COMMAND: &[(&str, &[&str])] = &[
    ("me", ME),
    ("overview", OVERVIEW),
    ("achievements", ACHIEVEMENTS),
    ("workouts list", WORKOUT_LIST),
    ("workouts get", WORKOUT),
    ("workouts graph", GRAPH),
    ("classes search", CLASS_LIST),
    ("classes get", CLASS),
    ("classes filters", FILTERS),
    ("classes categories", CATEGORIES),
    ("instructors list", INSTRUCTORS),
    ("library", LIBRARY),
    ("stack show", STACK),
    ("schedule list", SCHEDULE),
    ("schedule get", SCHEDULE),
];

/// Every write: what it changes and how to undo it, for `schema`.
pub(crate) const WRITES: &[(&str, &str, &str)] = &[
    (
        "bookmarks add",
        "bookmarks the class",
        "spinstack bookmarks remove <class>",
    ),
    (
        "bookmarks remove",
        "removes the class's bookmark",
        "spinstack bookmarks add <class>",
    ),
    (
        "stack add",
        "adds the class to the end of your Stack",
        "the output's `undo`: a `stack set` back to the Stack before",
    ),
    (
        "stack remove",
        "removes the class's first occurrence from your Stack",
        "the output's `undo`: a `stack set` back to the Stack before",
    ),
    (
        "stack set",
        "replaces your whole Stack (needs --yes)",
        "the output's `undo`: a `stack set` back to the Stack before",
    ),
    (
        "stack clear",
        "empties your Stack (needs --yes)",
        "the output's `undo`: a `stack set` back to the Stack before",
    ),
    (
        "schedule add",
        "puts the class on your calendar",
        "the output's `undo`: `schedule remove <new entry id>`",
    ),
    (
        "schedule move",
        "moves a calendar entry; it gets a new id",
        "the output's `undo`: a move back to the old time",
    ),
    (
        "schedule remove",
        "removes a calendar entry",
        "the output's `undo`: adding the class back at its time",
    ),
];
