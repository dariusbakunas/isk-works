import { PageHeader } from "../../../components/primitives";
import { ContractsTabs } from "../contracts-tabs";

// Contracts › Search: other players' public contracts in the regions you
// search, valued against ESI's average prices.
export function ContractSearchPage() {
  return (
    <>
      <PageHeader eyebrow="Trade" title="Contracts">
        Search other players' public contracts by item, group, price and distance, and see how each compares to market value.
      </PageHeader>
      <ContractsTabs />
    </>
  );
}
