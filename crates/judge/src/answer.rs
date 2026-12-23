use serde::{Deserialize, Serialize};

/// The answer to "does this event match?".
///
/// The order matters: `No < Unknown < Yes`. "And" is the smallest answer, "or" is the largest, and
/// "not" swaps yes with no and leaves unknown alone. This is Kleene's strong three-valued logic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    No,
    Unknown,
    Yes,
}

impl Answer {
    pub fn and(self, other: Self) -> Self {
        self.min(other)
    }

    pub fn or(self, other: Self) -> Self {
        self.max(other)
    }
}

impl std::ops::Not for Answer {
    type Output = Self;

    fn not(self) -> Self {
        match self {
            Answer::No => Answer::Yes,
            Answer::Unknown => Answer::Unknown,
            Answer::Yes => Answer::No,
        }
    }
}

impl From<bool> for Answer {
    fn from(yes: bool) -> Self {
        if yes { Answer::Yes } else { Answer::No }
    }
}

#[cfg(test)]
mod tests {
    use super::Answer::{self, *};

    #[test]
    fn truth_tables() {
        let all = [No, Unknown, Yes];
        let and: Vec<Answer> = all.iter().flat_map(|a| all.map(|b| a.and(b))).collect();
        let or: Vec<Answer> = all.iter().flat_map(|a| all.map(|b| a.or(b))).collect();
        assert_eq!(and, [No, No, No, No, Unknown, Unknown, No, Unknown, Yes]);
        assert_eq!(or, [No, Unknown, Yes, Unknown, Unknown, Yes, Yes, Yes, Yes]);
        assert_eq!(all.map(|a| !a), [Yes, Unknown, No]);
    }
}
