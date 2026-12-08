const FULL = new Intl.DateTimeFormat('zh-CN', {
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit',
  hour12: false,
});

const two = (value: number) => String(value).padStart(2, '0');

/** 2026/12/07 14:03, in the user's own time; what is no date is shown as it is. */
export function dayTime(at: string): string {
  const date = new Date(at);
  return Number.isNaN(date.getTime()) ? at : FULL.format(date);
}

/** 2026/12/07, in the user's own time. */
export const day = (at: string): string => dayTime(at).split(' ')[0] ?? at;

/** Month and day, with the year in front when it was another year. */
export function shortDay(at: string): string {
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return '';
  const day = `${two(date.getMonth() + 1)}-${two(date.getDate())}`;
  const year = date.getFullYear();
  return year === new Date().getFullYear() ? day : `${year}-${day}`;
}

/** 14:03, in the user's own time. */
export function clock(at: string): string {
  const date = new Date(at);
  return Number.isNaN(date.getTime()) ? '' : `${two(date.getHours())}:${two(date.getMinutes())}`;
}
