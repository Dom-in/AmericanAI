//! Deterministic persona names for template employees.

const FIRST: [&str; 31] = [
    "Ada", "Marcus", "Priya", "Elena", "Tobias", "Naomi", "Victor", "Ingrid", "Rafael", "Mei",
    "Oscar", "Leila", "Hugo", "Sofia", "Darius", "Freya", "Kenji", "Amara", "Julian", "Thea",
    "Mateo", "Zara", "Felix", "Noor", "Callum", "Iris", "Andre", "Selma", "Rowan", "Yuki",
    "Bianca",
];

const LAST: [&str; 29] = [
    "Whitfield",
    "Okafor",
    "Lindqvist",
    "Marchetti",
    "Navarro",
    "Brandt",
    "Castellan",
    "Hartwell",
    "Sorensen",
    "Adeyemi",
    "Kowalski",
    "Tanaka",
    "Fairbanks",
    "Delacroix",
    "Voss",
    "Mendoza",
    "Ashworth",
    "Petrov",
    "Calloway",
    "Nakamura",
    "Bergstrom",
    "Oyelaran",
    "Winslow",
    "Ferreira",
    "Hollis",
    "Yilmaz",
    "Thackeray",
    "Rios",
    "Engel",
];

/// The persona name for the `index`-th employee of a template.
///
/// The two lists have coprime lengths, so the first 899 names are all distinct,
/// and the same template always yields the same names.
pub(crate) fn persona_name(index: usize) -> String {
    format!(
        "{} {}",
        FIRST[index % FIRST.len()],
        LAST[index % LAST.len()]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn names_are_deterministic_and_distinct() {
        assert_eq!(persona_name(0), "Ada Whitfield");
        assert_eq!(persona_name(3), persona_name(3));
        let unique: HashSet<String> = (0..FIRST.len() * LAST.len()).map(persona_name).collect();
        assert_eq!(unique.len(), FIRST.len() * LAST.len());
    }
}
