const GENERIC_ROLE_LABELS = new Set([
  "candidate",
  "candidato",
  "candidata",
  "interviewer",
  "entrevistador",
  "entrevistadora",
  "speaker",
  "falante",
  "host",
  "anfitriao",
  "anfitrião",
  "guest",
  "convidado",
  "convidada",
  "client",
  "cliente",
  "participant",
  "participante",
  "moderator",
  "moderador",
  "presenter",
  "apresentador",
  "unknown",
  "desconhecido",
  "them",
  "me",
  "eu",
  "user",
  "usuario",
  "usuário",
  "assistant",
  "assistente",
  "narrator",
  "narrador",
  "recruiter",
  "recrutador",
  "person",
  "pessoa",
]);

const GENERIC_NUMBERED_ROLE_RE =
  /^(them|speaker|person|guest|participant|candidate|candidato|falante)\s*#?\d+$/i;

export function normalizeName(name: string): string {
  return name.normalize("NFKC").trim().toLowerCase().replace(/\s+/g, " ");
}

/**
 * True when `name` is a generic role/placeholder label (e.g. "Candidate",
 * "Interviewer", "Speaker 1") that should never be enrolled or matched as a
 * cross-meeting voiceprint because multiple unrelated people share the label.
 */
export function isGenericRoleLabel(name: string): boolean {
  const norm = normalizeName(name);
  if (!norm) return true;
  if (GENERIC_ROLE_LABELS.has(norm)) return true;
  if (GENERIC_NUMBERED_ROLE_RE.test(norm)) return true;
  return false;
}
