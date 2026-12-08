/** What a number field holds: its number, or nothing. */
export const numberOrBlank = (value: string): number | '' => (value === '' ? '' : Number(value));
