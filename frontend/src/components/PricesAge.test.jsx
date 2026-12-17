import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { PricesAge } from "./PricesAge";

describe("PricesAge", () => {
  it("shows the age and how often prices refresh", () => {
    render(<PricesAge pricesAsOf={new Date().toISOString()} refreshIntervalSecs={300} />);
    const status = screen.getByRole("status");
    expect(status).toHaveTextContent("Prices from just now");
    expect(status).toHaveAttribute("title", "Prices refresh every 5 min while the app is open.");
  });

  it("warns in words, not only color, when prices are too old", () => {
    const hourAgo = new Date(Date.now() - 60 * 60_000).toISOString();
    render(<PricesAge pricesAsOf={hourAgo} refreshIntervalSecs={300} />);
    expect(screen.getByRole("status")).toHaveTextContent("Prices from 1 h ago — may be outdated");
  });

  it("says how old the B3 quotes are, and why they lag, when there are any", () => {
    const b3 = new Date(Date.now() - 40 * 60_000).toISOString();
    render(<PricesAge pricesAsOf={new Date().toISOString()} refreshIntervalSecs={300} b3PricesAsOf={b3} />);
    const status = screen.getByRole("status");
    expect(status).toHaveTextContent(/Prices from just now · B3 quotes from \d{2}(:|\/)/);
    expect(status.getAttribute("title")).toContain("only while B3 is open");
  });

  it("shows nothing about B3 without B3 quotes", () => {
    render(<PricesAge pricesAsOf={new Date().toISOString()} refreshIntervalSecs={300} b3PricesAsOf={null} />);
    expect(screen.getByRole("status")).not.toHaveTextContent("B3");
  });
});
