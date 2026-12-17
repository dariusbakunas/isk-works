import { useEffect } from "react";
import { NavLink, useLocation } from "react-router";

const TABS = [
  { label: "My contracts", path: "/contracts" },
  { label: "Search", path: "/contracts/search" },
] as const;

// Each tab's filters live in its URL. Remember the last ones per tab, so
// going to Search and back returns to the same My contracts view.
const remembered = new Map<string, string>();

/** Test-only: start every test from bare tab links. */
export function forgetContractsTabs() {
  remembered.clear();
}

const tabClass = ({ isActive }: { isActive: boolean }) =>
  `inline-flex items-center border-b-2 px-2 py-1.5 text-sm transition ${
    isActive ? "border-primary font-semibold text-foreground" : "border-transparent text-muted hover:text-foreground"
  }`;

/** My contracts / Search, under the Contracts page header. */
export function ContractsTabs() {
  const location = useLocation();
  useEffect(() => {
    remembered.set(location.pathname, location.search);
  }, [location.pathname, location.search]);

  return (
    <nav aria-label="Contracts views" className="mb-3 flex items-stretch gap-2 border-b border-border">
      {TABS.map((tab) => (
        <NavLink
          className={tabClass}
          end
          key={tab.path}
          to={tab.path === location.pathname ? `${tab.path}${location.search}` : `${tab.path}${remembered.get(tab.path) ?? ""}`}
        >
          {tab.label}
        </NavLink>
      ))}
    </nav>
  );
}
