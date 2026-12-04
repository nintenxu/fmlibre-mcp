//! English names for codes a profile holds as numbers: squad statuses, kinds of contract, and contract clauses.
//!
//! Copied from FMLibreEditor v0.5.6 (`crates/fmlibre-core/src/export.rs`, GPL-3.0-or-later,
//! https://github.com/tozmoz/FMLibreEditor), where these lists are private to its export. They name the codes as the
//! game's English text does. A code a list does not know gets no name; the number is still shown. When moving to a
//! newer FMLibreEditor, compare these lists with its own.

/// The English name of a squad status, by the code a contract holds it as; as the app's English dictionary names it
/// (see FMLibreEditor's docs/recon/fm27-contracts.md).
pub fn squad_status_name(code: u8) -> Option<&'static str> {
    Some(match code {
        1 => "Star player",
        2 => "Important player",
        3 => "Regular starter",
        4 => "Squad player",
        5 => "Impact sub",
        7 => "Fringe player",
        9 => "Emergency backup",
        10 => "Breakthrough prospect",
        11 => "Future prospect",
        13 => "Youngster",
        14 => "B team regular",
        15 => "First-choice goalkeeper",
        16 => "Cup goalkeeper",
        17 => "Domestic cup goalkeeper",
        20 => "Backup",
        21 => "Emergency backup (goalkeeper)",
        22 => "Surplus to requirements",
        _ => return None,
    })
}

/// The English name of a kind of contract, by the code a contract holds it as; as the app's English dictionary names
/// it.
pub fn contract_type_name(code: u8) -> Option<&'static str> {
    Some(match code {
        0 => "Part-time contract",
        1 => "Full-time contract",
        2 => "Amateur contract",
        3 => "Youth contract",
        4 => "Non-contract",
        8 | 11 => "Senior contract",
        10 => "Senior minimum salary contract",
        _ => return None,
    })
}

/// The English name of a clause or bonus, by its kind; as the app's English dictionary names it (see
/// FMLibreEditor's docs/recon/fm27-contracts.md).
pub fn clause_name(kind: u16) -> Option<&'static str> {
    Some(match kind {
        0 => "Minimum fee release clause",
        1 => "Relegation release clause",
        2 => "Non promotion release clause",
        3 => "Yearly wage rise",
        4 => "Promotion wage rise",
        5 => "Relegation wage drop",
        6 => "Release clause for a staff role",
        8 => "Sell on fee percentage",
        9 => "Sell on fee profit percentage",
        10 => "Seasonal landmark goal bonus",
        11 => "One-year extension after league games (final season)",
        12 => "Match highest earner clause",
        13 => "Wage after reaching club league games",
        14 => "Top division promotion wage rise",
        15 => "Top division relegation wage drop",
        16 => "Minimum fee release clause (foreign clubs)",
        17 => "Minimum fee release clause (domestic clubs in higher division)",
        18 => "Minimum fee release clause (domestic clubs)",
        19 => "Wage after reaching international appearances",
        20 => "Percentage of wages paid by sponsor",
        21 => "Percentage of gate receipts paid to player",
        22 => "Optional contract extension by club",
        23 => "Waive club compensation for managerial role",
        25 => "One-year extension after league games (promoted final season)",
        26 => "One-year extension after league games (avoid relegation final season)",
        27 => "Minimum fee release clause (clubs in UEFA Champions League)",
        28 => "MLS guaranteed contract clause",
        29 => "Contract extension after promotion",
        30 => "Injury release clause",
        31 => "Minimum fee release clause (clubs in a continental competition)",
        32 => "Appearance fee",
        33 => "Goal bonus",
        34 => "Clean sheet bonus",
        37 => "International cap bonus",
        38 => "Unused substitute fee",
        39 => "Assist bonus",
        40 => "Seasonal landmark assist bonus",
        41 => "Seasonal landmark combined goal and assist bonus",
        54 => "Not shown in the game (54)",
        55 => "Active relegation release clause",
        56 => "Active non promotion release clause",
        58 => "Not shown in the game (58)",
        63 => "Not shown in the game (63)",
        _ => return None,
    })
}

/// The kind of a reason a player is unhappy, as FMLibreEditor's app names it: one he has told the club about, or one
/// he keeps to himself.
pub fn concern_kind_name(kind: u8) -> Option<&'static str> {
    match kind {
        1 => Some("Concerned"),
        2 => Some("Internal"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_as_fmlibreeditor_has_them() {
        assert_eq!(squad_status_name(4), Some("Squad player"));
        assert_eq!(squad_status_name(6), None);
        assert_eq!(contract_type_name(8), contract_type_name(11));
        assert_eq!(contract_type_name(1), Some("Full-time contract"));
        assert_eq!(clause_name(0), Some("Minimum fee release clause"));
        assert_eq!(clause_name(32), Some("Appearance fee"));
        assert_eq!(clause_name(7), None);
        assert_eq!(concern_kind_name(2), Some("Internal"));
    }
}
