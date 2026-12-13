import { describe, expect, it } from "vitest";
import { DEFAULT_TIMES, GREETINGS, greetingText, nextGreeting, validTimes } from "../src/utils/greeting";

describe("Приветствия", () => {
  const local = (h: number, m: number) => new Date(2026, 11, 13, h, m, 0, 0);

  it.each([
    [0, 0, "Доброй ночи"], [3, 59, "Доброй ночи"],
    [4, 0, "Доброе утро"], [11, 59, "Доброе утро"],
    [12, 0, "Добрый день"], [16, 59, "Добрый день"],
    [17, 0, "Добрый вечер"], [23, 59, "Добрый вечер"],
  ] as const)("%i:%i — %s", (h, m, text) => {
    expect(greetingText(DEFAULT_TIMES, local(h, m))).toBe(text);
  });

  it("поддерживает границы с минутами и ночной период через полночь", () => {
    const times = ["07:15", "13:25", "18:40", "23:55"];
    expect(validTimes(times)).toBe(true);
    for (let i = 0; i < 1440; i++) {
      const expected = i < 435 ? 3 : i < 805 ? 0 : i < 1120 ? 1 : i < 1435 ? 2 : 3;
      expect(greetingText(times, local(0, i))).toBe(GREETINGS[expected]);
    }
  });

  it("вычисляет следующее приветствие после полуночи и на точной границе", () => {
    expect(nextGreeting(DEFAULT_TIMES, local(23, 59))).toBe(60_000);
    expect(nextGreeting(DEFAULT_TIMES, local(4, 0))).toBe(8 * 3600_000);
    expect(nextGreeting(["05:20", "12:00", "16:00", "01:30"], local(23, 59))).toBe(91 * 60_000);
  });

  it("отклоняет одинаковые, переставленные и неполные значения", () => {
    expect(validTimes(["04:00", "04:00", "17:00", "23:00"])).toBe(false);
    expect(validTimes(["04:00", "18:00", "17:00", "01:00"])).toBe(false);
    expect(validTimes(["04:00", "08:60", "17:00", "01:00"])).toBe(false);
    expect(validTimes(["04:00", "12:00", "17:00", ""])).toBe(false);
    expect(validTimes(["04:00", "12:00", "17:00"])).toBe(false);
  });
});
