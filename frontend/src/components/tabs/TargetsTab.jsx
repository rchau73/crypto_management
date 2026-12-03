import { SubTabs } from "../SubTabs";
import { selectedTab } from "../../utils/navigation";
import { PortfolioTargetsTab } from "./PortfolioTargetsTab";
import { BarcaTargetsTab } from "./BarcaTargetsTab";
import { ExchangeBalancesTab } from "./ExchangeBalancesTab";

const TABS = [
  { key: "asset", label: "Asset targets" },
  { key: "barca", label: "BARCA targets" },
  { key: "exchange", label: "Exchange balances" },
];

// Targets: what each asset and each BARCA bucket should weigh, and each
// exchange's balances to reconcile with its report. Only mounted for users
// who may edit this account. `allocations` gives the live prices.
export function TargetsTab({ params, onParamsChange, allocations }) {
  const tab = selectedTab(TABS, params.tab);
  return (
    <>
      <SubTabs title="Targets" tabs={TABS} current={tab} onChange={(key) => onParamsChange({ tab: key })} />
      {tab === "asset" && <PortfolioTargetsTab />}
      {tab === "barca" && <BarcaTargetsTab />}
      {tab === "exchange" && (
        <ExchangeBalancesTab allocations={allocations} params={params} onParamsChange={onParamsChange} />
      )}
    </>
  );
}
