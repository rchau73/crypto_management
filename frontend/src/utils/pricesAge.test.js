import { describe, expect, it } from "vitest";
import { describeB3Age, describePricesAge } from "./pricesAge";

const AS_OF = "2026-11-02T22:00:00+00:00";
const at = (minutes) => new Date(AS_OF).getTime() + minutes * 60_000;
const FIVE_MIN = 300;

describe("describePricesAge", () => {
  it("says loading before the first answer", () => {
    expect(describePricesAge(null, FIVE_MIN)).toEqual({ label: "Loading prices…", stale: false });
  });

  it("words the age in minutes, then hours, then the BRT date", () => {
    expect(describePricesAge(AS_OF, FIVE_MIN, at(0.5)).label).toBe("Prices from just now");
    expect(describePricesAge(AS_OF, FIVE_MIN, at(4)).label).toBe("Prices from 4 min ago");
    expect(describePricesAge(AS_OF, FIVE_MIN, at(130)).label).toBe("Prices from 2 h ago");
    expect(describePricesAge(AS_OF, FIVE_MIN, at(60 * 30)).label).toBe("Prices from 2026-11-02 19:00");
  });

  it("is stale only past two refresh intervals", () => {
    expect(describePricesAge(AS_OF, FIVE_MIN, at(9)).stale).toBe(false);
    expect(describePricesAge(AS_OF, FIVE_MIN, at(11)).stale).toBe(true);
  });

  it("never calls prices stale without a known interval, and flags an unreadable time", () => {
    expect(describePricesAge(AS_OF, 0, at(600)).stale).toBe(false);
    expect(describePricesAge("garbage", FIVE_MIN, at(1))).toEqual({ label: "Prices: unknown time", stale: true });
  });

  it("treats a clock slightly behind the server as just now, not negative", () => {
    expect(describePricesAge(AS_OF, FIVE_MIN, at(-1)).label).toBe("Prices from just now");
  });
});

describe("describeB3Age", () => {
  // 17:00 UTC = 14:00 BRT on Tuesday 2026-12-15.
  const NOW = new Date("2026-12-15T17:00:00Z").getTime();

  it("is null without B3 quotes", () => {
    expect(describeB3Age(null, NOW)).toBeNull();
  });

  it("gives the BRT time for a quote from today", () => {
    expect(describeB3Age("2026-12-15T16:30:00Z", NOW)).toBe("B3 quotes from 13:30");
  });

  it("adds the date for an older quote, e.g. Friday's close on Monday", () => {
    expect(describeB3Age("2026-12-11T20:30:00Z", NOW)).toBe("B3 quotes from 11/12 17:30");
  });

  it("uses the BRT day, not the UTC day", () => {
    // 01:00 UTC on the 16th is still 22:00 on the 15th in BRT.
    const lateEvening = new Date("2026-12-16T01:00:00Z").getTime();
    expect(describeB3Age("2026-12-15T20:00:00Z", lateEvening)).toBe("B3 quotes from 17:00");
  });

  it("says so when the time is unreadable", () => {
    expect(describeB3Age("garbage", NOW)).toBe("B3 quotes: unknown time");
  });
});
