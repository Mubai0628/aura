// Leave numbers, code and intentional emphasis alone. Only full repeated
// clauses or isolated hesitation sounds qualify, and the raw draft is reversible.
export function tidySpeech(raw: string) {
  const text = raw
    .replace(/(^|[，。！？,!?、]\s*)(?:嗯+|呃+|额+|u+h+|u+m+)[,，、\s]+/giu, '$1')
    .replace(/(^|[，。！？,!?、]\s*)([\p{L} ]{3,60})[,，、]\s*\2(?=[，。！？,!?、.]|$)/giu, '$1$2')
    .replace(/\b(um+|uh+)\s+(?=[a-z])/giu, '')
    .trim();
  return text || raw;
}
