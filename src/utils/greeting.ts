/** Начало каждого периода по местным часам, включая переход через полночь. */
export const DEFAULT_TIMES = ["04:00", "12:00", "17:00", "00:00"];
export const GREETINGS = ["Доброе утро", "Добрый день", "Добрый вечер", "Доброй ночи"];

export function validTimes(times: string[]): boolean {
  if (times.length !== 4 || !times.every((t) => /^([01]\d|2[0-3]):[0-5]\d$/.test(t))) return false;
  return times.filter((t, i) => t >= times[(i + 1) % 4]).length === 1;
}

function minuteOfDay(time: string): number {
  const [hours, minutes] = time.split(":").map(Number);
  return hours * 60 + minutes;
}

export function greetingText(times: string[], now = new Date()): string {
  const minute = now.getHours() * 60 + now.getMinutes();
  const elapsed = times.map((t) => (minute - minuteOfDay(t) + 1440) % 1440);
  return GREETINGS[elapsed.indexOf(Math.min(...elapsed))];
}

/** Таймер до ближайшей границы. Локальная дата учитывает смену дня и часового пояса. */
export function nextGreeting(times: string[], now = new Date()): number {
  return Math.min(...times.map((time) => {
    const next = new Date(now);
    next.setHours(0, minuteOfDay(time), 0, 0);
    if (next <= now) next.setDate(next.getDate() + 1);
    return next.getTime() - now.getTime();
  }));
}
