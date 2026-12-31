//! Names of speakers (`speaker-labels.ts`).

use openstyle_providers::{js, re};
use unicode_normalization::UnicodeNormalization;

/// Names of a role and not of a person, in English and Portuguese.
const ROLES: &str = "candidate candidato candidata interviewer entrevistador entrevistadora speaker falante host anfitriao anfitrião guest convidado convidada client cliente participant participante moderator moderador presenter apresentador unknown desconhecido them me eu user usuario usuário assistant assistente narrator narrador recruiter recrutador person pessoa";

pub fn normalize(name: &str) -> String {
    let name: String = name.nfkc().collect();
    js::words(&name.to_lowercase()).join(" ")
}

/// "Candidate" or "Speaker 1": several persons have it, so it never becomes a voice that the app
/// looks for in other meetings.
pub fn is_role(name: &str) -> bool {
    let name = normalize(name);
    let numbered = re!(
        r"^(them|speaker|person|guest|participant|candidate|candidato|falante)\s*#?\d+$",
        "i"
    );
    name.is_empty() || ROLES.split(' ').any(|r| r == name) || numbered.test(&name)
}
