/** A window may answer its own request. Only the installer and Main can initiate one. */
export const EXIT_QUESTION = 'aura:v1:installer-question';
export const EXIT_ANSWER = 'aura:v1:installer-answer';
const phases = ['inspect', 'intent', 'save', 'seal', 'resume'] as const;
const results = ['ok', 'cancelled', 'recording', 'editor', 'drafts', 'busy', 'failed'] as const;
export type ExitQuestion = { id: string; phase: (typeof phases)[number] };
export type ExitAnswer = { result: (typeof results)[number]; drafts: number };
export type InstallerListener = (question: ExitQuestion) => Promise<ExitAnswer>;

export function isExitQuestion(value: unknown): value is ExitQuestion {
  if (!value || typeof value !== 'object' || Object.keys(value).length !== 2) return false;
  const { id, phase } = value as Partial<ExitQuestion>;
  return typeof id === 'string' && /^[0-9a-f]{32}$/u.test(id) && !!phase && phases.includes(phase);
}

export function isExitAnswer(value: unknown): value is ExitAnswer {
  if (!value || typeof value !== 'object' || Object.keys(value).length !== 2) return false;
  const { result, drafts } = value as Partial<ExitAnswer>;
  return (
    !!result &&
    results.includes(result) &&
    typeof drafts === 'number' &&
    Number.isSafeInteger(drafts) &&
    drafts >= 0 &&
    drafts <= 1_000_000
  );
}
