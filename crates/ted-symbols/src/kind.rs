//! How a kind of symbol is shown.

use telaio_syntax::SymbolKind;

/// The letter of a symbol's kind in the search and in Find usages: `C` a type, `M` a method or a function, `F` a
/// field or a constant (design `ted 1.5.0`).
pub fn kind_letter(kind: SymbolKind) -> char {
    match kind {
        SymbolKind::Method | SymbolKind::Constructor | SymbolKind::Function | SymbolKind::Macro => {
            'M'
        }
        SymbolKind::Field | SymbolKind::Constant => 'F',
        // Maven and GitLab CI (#177, #178).
        SymbolKind::Dependency => 'D',
        SymbolKind::Plugin => 'P',
        SymbolKind::Variable => 'V',
        SymbolKind::Stage => 'S',
        SymbolKind::Job => 'J',
        SymbolKind::Template => '&',
        _ => 'C',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_per_kind() {
        assert_eq!(kind_letter(SymbolKind::Interface), 'C');
        assert_eq!(kind_letter(SymbolKind::Function), 'M');
        assert_eq!(kind_letter(SymbolKind::Constant), 'F');
    }
}
