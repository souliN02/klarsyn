import { expect, test } from "vitest";
import { speak } from "../../lib/language";
import { Meter } from "./meter";
import { Service } from "./service";

test("the window knows whether the service answers", async () => {
  const status = { names: 5, state: "up_to_date" as const };
  let runs = false;
  const service = new Service({
    status: () => (runs ? Promise.resolve(status) : Promise.reject("not_running")),
  });
  await service.check();
  expect(service.view).toEqual({ status: null, problem: "not_running" });
  runs = true;
  await service.check();
  expect(service.view).toEqual({ status, problem: null });
});

test("the meter counts a key press until its own rows or newer ones are painted", () => {
  const meter = new Meter();
  expect(meter.result()).toBeNull();
  meter.pressed(100);
  meter.pressed(150); // the first search was dropped for this one
  meter.painted(180);
  expect(meter.result()).toEqual({ last: 30, most: 80, keys: 2 });
  for (let key = 0; key < 100; key++) {
    meter.pressed(1000);
    meter.painted(key < 5 ? 1200 : 1010);
  }
  expect(meter.result()).toEqual({ last: 10, most: 10, keys: 100 });
});

test("sizes and dates look the way each language writes them", () => {
  const now = () => new Date(2026, 11, 28, 12, 0);
  const [english, danish] = [speak("en", now), speak("da", now)];
  const seconds = (...when: [number, number, number, number, number]) =>
    new Date(...when).getTime() / 1000;
  expect([0, 999, 1000, 48_000, 1_258_291, 2 ** 40].map(english.size)).toEqual([
    "0 B",
    "999 B",
    "1 KB",
    "47 KB",
    "1.2 MB",
    "1 TB",
  ]);
  expect(danish.size(1_258_291)).toBe("1,2 MB");
  expect([english.number(2_205_138), danish.number(2_205_138)]).toEqual(["2,205,138", "2.205.138"]);
  expect(english.date(seconds(2026, 11, 28, 9, 5))).toBe("09:05");
  expect(english.date(seconds(2026, 4, 11, 9, 5))).toBe("11 May");
  expect(english.date(seconds(2024, 7, 19, 9, 5))).toBe("19 Aug 2024");
  expect(danish.date(seconds(2026, 4, 11, 9, 5))).toBe("11. maj");
  expect(english.date(0)).toBe("");
});
