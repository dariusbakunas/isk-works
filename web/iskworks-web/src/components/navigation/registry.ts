import {
  ArrowLeftRight,
  BarChart2,
  Boxes,
  Building2,
  CalendarDays,
  ChartLine,
  Factory,
  Globe2,
  Flame,
  FlaskConical,
  GraduationCap,
  Hammer,
  Handshake,
  Hourglass,
  Kanban,
  Landmark,
  LayoutDashboard,
  Rocket,
  ScrollText,
  Shield,
  Store,
  Tags,
  Users,
  Warehouse,
  type LucideIcon,
} from "lucide-react";

/** A page under a nav item: a tab on its parent page and a palette entry; the rail shows only the parent. */
export interface NavChild {
  label: string;
  path: string;
  keywords?: string[];
}

export interface NavItem {
  label: string;
  path: string;
  icon: LucideIcon;
  /** Extra words the command palette matches, e.g. "wallet" for Finance. */
  keywords?: string[];
  children?: NavChild[];
}

export interface NavGroup {
  id: "pilots" | "industry" | "stock" | "trade";
  label: string;
  items: NavItem[];
}

/** A registry entry a location resolves to; a child carries its parent's icon. */
export interface NavEntry {
  label: string;
  path: string;
  icon: LucideIcon;
  parent?: NavItem;
}

// The one list of app pages: the primary nav and the command palette read it.
// Overview is the home page (`/`), so it leads.
export const navGroups: NavGroup[] = [
  {
    id: "pilots",
    label: "Pilots",
    items: [
      { label: "Overview", path: "/", icon: LayoutDashboard, keywords: ["home", "dashboard"] },
      { label: "Characters", path: "/characters", icon: Users, keywords: ["alts"] },
      {
        label: "Skills",
        path: "/skills",
        icon: GraduationCap,
        children: [{ label: "Plans", path: "/skills/plans" }],
      },
      { label: "Fittings", path: "/fittings", icon: Rocket, keywords: ["fits"] },
      { label: "Calendar", path: "/calendar", icon: CalendarDays, keywords: ["timers", "events"] },
    ],
  },
  {
    id: "industry",
    label: "Industry",
    items: [
      {
        label: "Builds",
        path: "/builds",
        icon: Factory,
        children: [{ label: "New build", path: "/builds/new" }],
      },
      { label: "Blueprints", path: "/builds/blueprints", icon: ScrollText, keywords: ["bp", "bpo", "bpc"] },
      { label: "Invention", path: "/invention", icon: FlaskConical, keywords: ["decryptor", "datacore", "t2"] },
      { label: "Board", path: "/board", icon: Kanban, keywords: ["kanban", "tickets"] },
      {
        label: "Jobs",
        path: "/jobs",
        icon: Hammer,
        children: [{ label: "History", path: "/jobs/history" }],
      },
      {
        label: "Facilities",
        path: "/facilities",
        icon: Building2,
        children: [{ label: "Defaults", path: "/facilities/defaults" }],
      },
      {
        label: "Planetary",
        path: "/planetary",
        icon: Globe2,
        keywords: ["pi"],
        children: [
          { label: "Planner", path: "/planetary/planner" },
          { label: "Plans", path: "/planetary/plans" },
        ],
      },
      { label: "Opportunities", path: "/opportunities", icon: BarChart2 },
    ],
  },
  {
    id: "stock",
    label: "Stock",
    items: [
      { label: "Inventory", path: "/inventory", icon: Boxes },
      { label: "Runway", path: "/inventory/runway", icon: Hourglass },
      { label: "Consumption", path: "/inventory/consumption", icon: Flame },
      { label: "Assets", path: "/assets", icon: Warehouse },
    ],
  },
  {
    id: "trade",
    label: "Trade",
    items: [
      { label: "Market", path: "/market", icon: Store },
      { label: "Market Orders", path: "/market-orders", icon: ArrowLeftRight, keywords: ["orders"] },
      {
        label: "Contracts",
        path: "/contracts",
        icon: Handshake,
        keywords: ["contracts", "courier", "auction"],
        children: [{ label: "Search", path: "/contracts/search", keywords: ["contract search", "public contracts"] }],
      },
      {
        label: "Price Overrides",
        path: "/prices",
        icon: Tags,
        keywords: ["prices"],
        children: [
          { label: "Market imports", path: "/prices/imports" },
          { label: "New price source", path: "/prices/new" },
        ],
      },
      {
        label: "Finance",
        path: "/finance",
        icon: Landmark,
        keywords: ["wallet", "journal"],
        children: [{ label: "Transactions", path: "/finance/transactions" }],
      },
      { label: "Analytics", path: "/finance/analytics", icon: ChartLine, keywords: ["finance", "profit"] },
    ],
  },
];

/** Opened from the account menu and ⌘K; not a nav item, so the rail doesn't show it. */
export const AGENT_ACCESS_PATH = "/settings/agent-access";

export const adminNavItem: NavItem = { label: "Admin", path: "/admin", icon: Shield };

/** Every nav item in display order, with Admin last for admins. */
export function flatNavItems(isAdmin: boolean): NavItem[] {
  const items = navGroups.flatMap((group) => group.items);
  return isAdmin ? [...items, adminNavItem] : items;
}

/** Whole path segments only: "/market" must not light up on "/market-orders". */
export function isNavPathActive(pathname: string, path: string): boolean {
  return pathname === path || (path !== "/" && pathname.startsWith(`${path}/`));
}

/**
 * The rail row a location lights: the most specific item, so /builds/blueprints
 * lights Blueprints rather than Builds, even though Blueprints lives under /builds.
 */
export function activeNavItemPath(pathname: string, items: NavItem[]): string | null {
  let best: string | null = null;
  for (const item of items) {
    if (isNavPathActive(pathname, item.path) && (!best || item.path.length > best.length)) best = item.path;
  }
  return best;
}

/** The most specific item or child a location belongs to, or null. */
export function resolveNavEntry(pathname: string): NavEntry | null {
  let best: NavEntry | null = null;
  for (const item of flatNavItems(true)) {
    const candidates: NavEntry[] = [
      { label: item.label, path: item.path, icon: item.icon },
      ...(item.children ?? []).map((child) => ({ label: child.label, path: child.path, icon: item.icon, parent: item })),
    ];
    for (const candidate of candidates) {
      if (isNavPathActive(pathname, candidate.path) && (!best || candidate.path.length > best.path.length)) {
        best = candidate;
      }
    }
  }
  return best;
}
