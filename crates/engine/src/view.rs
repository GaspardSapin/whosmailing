//! Domain types to bridge DTOs (spec 03 section 8.1). Every string that comes from the server or from the
//! database passes through `sanitize_clip` here, so a hostile mailbox name or address cannot reach the CLI, the
//! shell or the UI with a control character, an invisible character or an unbounded length.

use whosmailing_bridge::text::sanitize_clip;
use whosmailing_bridge::{
    AccountMethod, ConnectedAccount, CredentialState, ExamineView, FolderList, FolderView,
    SpecialUse as WireUse,
};
use whosmailing_imap::{Capabilities, MailboxInfo, MailboxList, MailboxStatus, SpecialUse};

/// Longest folder name or address shown, in characters (ellipsis included).
pub(crate) const MAX_NAME_CHARS: usize = 256;

/// The wire role of an IMAP role.
pub(crate) fn special_use(role: SpecialUse) -> WireUse {
    match role {
        SpecialUse::All => WireUse::All,
        SpecialUse::Archive => WireUse::Archive,
        SpecialUse::Drafts => WireUse::Drafts,
        SpecialUse::Flagged => WireUse::Flagged,
        SpecialUse::Important => WireUse::Important,
        SpecialUse::Junk => WireUse::Junk,
        SpecialUse::Sent => WireUse::Sent,
        SpecialUse::Trash => WireUse::Trash,
        // `SpecialUse` is `#[non_exhaustive]`: a role this build does not know is shown as the closest neutral one.
        _ => WireUse::Archive,
    }
}

/// One mailbox as shown to the user.
pub(crate) fn folder_view(info: &MailboxInfo) -> FolderView {
    FolderView {
        name: sanitize_clip(info.name.display(), MAX_NAME_CHARS),
        wire_name: sanitize_clip(info.name.wire(), MAX_NAME_CHARS),
        delimiter: info.delimiter.map(String::from),
        special_use: info.special_use.map(special_use),
        is_inbox: info.name.is_inbox(),
        selectable: info.selectable,
    }
}

/// The capabilities as plain strings (already uppercase, bounded and printable ASCII).
fn capability_list(capabilities: &Capabilities) -> Vec<String> {
    capabilities.as_slice().to_vec()
}

/// A `LIST` result as the wire `FolderList`.
pub(crate) fn folder_list(list: &MailboxList, capabilities: &Capabilities) -> FolderList {
    FolderList {
        folders: list.mailboxes.iter().map(folder_view).collect(),
        missing_special_use: list
            .missing_expected()
            .into_iter()
            .map(special_use)
            .collect(),
        dropped: list.dropped,
        capabilities: capability_list(capabilities),
    }
}

/// A connected account: the id, the sanitized address, its method and the state of its credentials.
pub(crate) fn connected_account(
    id: u32,
    email: &str,
    method: AccountMethod,
    credentials: CredentialState,
) -> ConnectedAccount {
    ConnectedAccount {
        id,
        email: sanitize_clip(email, MAX_NAME_CHARS),
        method,
        credentials,
        // Step 4 wave 2 fills it from the store (`Engine::accounts`); until then an account has no scan summary.
        scan: None,
    }
}

/// The counters of one `EXAMINE`.
pub(crate) fn examine_view(
    account: ConnectedAccount,
    mailbox: &MailboxInfo,
    status: &MailboxStatus,
    capabilities: &Capabilities,
) -> ExamineView {
    ExamineView {
        account,
        mailbox: folder_view(mailbox),
        read_only: status.read_only,
        exists: status.exists,
        recent: status.recent,
        uid_validity: status.uid_validity,
        uid_next: status.uid_next,
        highest_modseq: status.highest_modseq,
        capabilities: capability_list(capabilities),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_role_maps_to_its_wire_name() {
        let pairs = [
            (SpecialUse::All, "all"),
            (SpecialUse::Archive, "archive"),
            (SpecialUse::Drafts, "drafts"),
            (SpecialUse::Flagged, "flagged"),
            (SpecialUse::Important, "important"),
            (SpecialUse::Junk, "junk"),
            (SpecialUse::Sent, "sent"),
            (SpecialUse::Trash, "trash"),
        ];
        for (role, name) in pairs {
            // The variants are named like their wire text, capitalized.
            assert_eq!(
                format!("{:?}", special_use(role)).to_ascii_lowercase(),
                name
            );
            assert_eq!(role.as_str(), name);
        }
    }

    #[test]
    fn an_address_is_sanitized_and_clipped() {
        let hostile = format!("a\u{202E}b@gmail.com{}", "x".repeat(400));
        let view = connected_account(3, &hostile, AccountMethod::OAuth, CredentialState::Present);
        assert_eq!(view.id, 3);
        assert_eq!(view.email.chars().count(), MAX_NAME_CHARS);
        assert!(view.email.starts_with("a\u{FFFD}b@gmail.com"));
        assert!(view.email.ends_with('\u{2026}'));
    }
}
