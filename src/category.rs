//! The four kinds of log line. Each has its own file, and its own column in every line, so one `grep` picks one kind out.

/// What a log line is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    /// One line per request to the service: who asked for what, what came back, how long it took.
    Access,
    /// Everything the program says about itself: start-up, warnings, errors, decisions (`branch!`).
    App,
    /// Work that runs on a schedule or in the background: a daily job, a clean-up pass, a retry loop.
    Job,
    /// Calls to an outside engine or dependency that are worth timing on their own (here, Stockfish searches).
    Engine,
}

impl Category {
    pub const ALL: [Category; 4] = [
        Category::Access,
        Category::App,
        Category::Job,
        Category::Engine,
    ];

    /// The word in the log line's category column, always six characters wide.
    pub fn column(self) -> &'static str {
        match self {
            Category::Access => "ACCESS",
            Category::App => "APP   ",
            Category::Job => "JOB   ",
            Category::Engine => "ENGINE",
        }
    }

    /// The name of the file (without the prefix and extension): `access`, `app`, `jobs`, `engine`.
    pub fn file_stem(self) -> &'static str {
        match self {
            Category::Access => "access",
            Category::App => "app",
            Category::Job => "jobs",
            Category::Engine => "engine",
        }
    }

    /// The tracing target that sends an event to this category.
    pub fn target(self) -> &'static str {
        match self {
            Category::Access => "access",
            Category::App => "app",
            Category::Job => "job",
            Category::Engine => "engine",
        }
    }

    /// Reads a name such as `access`, `app`, `job` or `jobs`, `engine`, in any case.
    pub fn parse(name: &str) -> Option<Category> {
        match name.trim().to_ascii_lowercase().as_str() {
            "access" => Some(Category::Access),
            "app" | "application" => Some(Category::App),
            "job" | "jobs" => Some(Category::Job),
            "engine" => Some(Category::Engine),
            _ => None,
        }
    }

    fn bit(self) -> u8 {
        match self {
            Category::Access => 1,
            Category::App => 2,
            Category::Job => 4,
            Category::Engine => 8,
        }
    }
}

/// Which category an event belongs to, from its tracing target. `access`, `job` and `engine` are their own; everything else
/// (the program's own modules, `branch`, `timer`, libraries such as `sqlx`) is `App`.
pub fn category_of(target: &str) -> Category {
    match target {
        "access" => Category::Access,
        "job" => Category::Job,
        "engine" => Category::Engine,
        _ => Category::App,
    }
}

/// A set of categories. Cheap to copy into a filter closure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Categories(u8);

impl Categories {
    pub fn of(list: &[Category]) -> Categories {
        Categories(list.iter().fold(0, |bits, c| bits | c.bit()))
    }

    pub fn contains(self, category: Category) -> bool {
        self.0 & category.bit() != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}
