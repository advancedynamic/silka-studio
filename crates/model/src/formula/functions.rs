//! The functions of the formula language.

/// A function by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Function {
    If,
    And,
    Or,
    Not,
    Count,
    Sum,
    Average,
    Min,
    Max,
    Round,
    Abs,
    Concat,
    Upper,
    Lower,
    Trim,
    Len,
    Contains,
    Today,
    Now,
    DateAdd,
    Format,
    FilterCount,
    First,
    Last,
    Empty,
    Default,
}

struct Info {
    function: Function,
    name: &'static str,
    signature: &'static str,
    help: &'static str,
    /// Fewest and most arguments.
    count: (usize, usize),
}

const ANY: usize = usize::MAX;

macro_rules! functions {
    ($($id:ident $name:literal $signature:literal $least:literal $most:expr, $help:literal;)*) => {
        const INFOS: &[Info] = &[$(Info {
            function: Function::$id,
            name: $name,
            signature: $signature,
            help: $help,
            count: ($least, $most),
        }),*];
        impl Function {
            /// Every function, in the order of the documentation.
            pub const ALL: &'static [Function] = &[$(Function::$id),*];
        }
    };
}

functions! {
    If "IF" "IF(condition, then, otherwise)" 2 3, "Chooses between two values.";
    And "AND" "AND(a, b, …)" 1 ANY, "Yes when everything is yes.";
    Or "OR" "OR(a, b, …)" 1 ANY, "Yes when at least one is yes.";
    Not "NOT" "NOT(a)" 1 1, "Turns yes into no and no into yes.";
    Count "COUNT" "COUNT(list)" 1 1, "How many items a list has.";
    Sum "SUM" "SUM(list, \"field\")" 1 ANY, "Adds numbers, or one field of every row.";
    Average "AVERAGE" "AVERAGE(list, \"field\")" 1 ANY, "The average of numbers, or of one field of every row.";
    Min "MIN" "MIN(list, \"field\")" 1 ANY, "The smallest number or earliest date.";
    Max "MAX" "MAX(list, \"field\")" 1 ANY, "The largest number or latest date.";
    Round "ROUND" "ROUND(number, digits)" 1 2, "Rounds to a number of digits after the point.";
    Abs "ABS" "ABS(number)" 1 1, "The number without its minus sign.";
    Concat "CONCAT" "CONCAT(a, b, …)" 1 ANY, "Joins texts.";
    Upper "UPPER" "UPPER(text)" 1 1, "The text in CAPITALS.";
    Lower "LOWER" "LOWER(text)" 1 1, "The text in small letters.";
    Trim "TRIM" "TRIM(text)" 1 1, "The text without spaces at both ends.";
    Len "LEN" "LEN(text)" 1 1, "How many characters a text has.";
    Contains "CONTAINS" "CONTAINS(text, part)" 2 2, "Yes when a text has this part, or a list has this item.";
    Today "TODAY" "TODAY()" 0 0, "The date of today.";
    Now "NOW" "NOW()" 0 0, "The date and time of this moment.";
    DateAdd "DATE_ADD" "DATE_ADD(date, amount, \"days\")" 2 3, "Moves a date by days, weeks, months, years, hours or minutes.";
    Format "FORMAT" "FORMAT(value, \"currency\")" 2 3, "Shows a number or date as currency, percent, number, integer, date, long date, time or date and time, or with a pattern such as \"0.00\" or \"dd/MM/yyyy\".";
    FilterCount "FILTER_COUNT" "FILTER_COUNT(list, item.status = \"Open\")" 2 3, "How many rows match a condition.";
    First "FIRST" "FIRST(list)" 1 1, "The first item of a list.";
    Last "LAST" "LAST(list)" 1 1, "The last item of a list.";
    Empty "EMPTY" "EMPTY(value)" 1 1, "Yes when there is nothing in it.";
    Default "DEFAULT" "DEFAULT(value, instead)" 2 2, "Uses another value when the first one is empty.";
}

impl Function {
    fn info(self) -> &'static Info {
        &INFOS[self as usize]
    }

    pub fn name(self) -> &'static str {
        self.info().name
    }

    /// How it is written, for example `ROUND(number, digits)`.
    pub fn signature(self) -> &'static str {
        self.info().signature
    }

    /// What it does, in one sentence.
    pub fn help(self) -> &'static str {
        self.info().help
    }

    /// The fewest and most arguments; `usize::MAX` means no upper limit.
    pub fn argument_count(self) -> (usize, usize) {
        self.info().count
    }

    /// Finds a function by name, in capitals or not.
    pub fn from_name(name: &str) -> Option<Self> {
        INFOS
            .iter()
            .find(|info| info.name.eq_ignore_ascii_case(name))
            .map(|info| info.function)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_in_the_order_of_the_enum() {
        for (info, function) in INFOS.iter().zip(Function::ALL) {
            assert_eq!(info.function, *function);
            assert_eq!(function.info().name, info.name);
            assert!(info.signature.starts_with(info.name));
            assert_eq!(
                Function::from_name(&info.name.to_lowercase()),
                Some(*function)
            );
        }
    }
}
