import { SectionNav } from "../lib/list";
import { useCan } from "../lib/session-store";

export function MarketingNav() {
  const can = useCan();
  return (
    <SectionNav
      label="Marketing pages"
      items={[
        ["/marketing", "Campaigns", true],
        ["/marketing/segments", "Segments", true],
        ["/marketing/insights", "Insights", true],
        ["/marketing/suppressions", "Do not contact", can("marketing.manage")],
      ]}
    />
  );
}
