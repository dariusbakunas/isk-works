import { ChevronDown, Copy } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router";

import { listCharacters, type CharacterRosterEntry } from "../../api/characters";
import {
  getTypeInfo,
  getTypeUsedIn,
  getTypeUsedWith,
  getTypeVariations,
  type MetaGroupList,
  type TypeInfo,
  type UsedInPage,
  type UsedWithView,
} from "../../api/types";
import { addShoppingItems } from "../../api/shopping-list";
import { ApiError } from "../../api/workspace";
import { formatIskCompact, formatIskSummary } from "../../components/money";
import { AddToShoppingList } from "../../components/shopping-list/add-to-shopping-list";
import type { ToolWindowRenderProps } from "../../components/tool-windows/tool-windows-context";
import { useToolWindows } from "../../components/tool-windows/tool-windows-context";
import { useLoad, type Loaded } from "../../hooks/use-load";
import {
  TYPE_INFO_KIND,
  currentEntry,
  newTypeInfoState,
  rememberLoaded,
  showType,
  withActivity,
  withPilot,
  withTab,
  type OwnedBlueprint,
  type TypeInfoWindowState,
} from "../../components/type-info/type-info-state";
import { BlueprintSection } from "./blueprint-section";
import { TypeIcon } from "./meta-tag";
import type { OpenType } from "./rich-text";
import {
  AttributesSection,
  DescriptionSection,
  IndustrySection,
  LoadingRows,
  MetaGroupLists,
  NotInStaticData,
  RequirementsSection,
  SectionError,
  TraitsSection,
  hasBasics,
} from "./type-info-sections";

export type TypeInfoTab = "Description" | "Attributes" | "Traits" | "Requirements" | "Variations" | "Used with" | "Industry";

/** Below this width only three tabs fit; the rest go under "More" (spec §9.1). */
const NARROW_WIDTH = 420;
const FIRST_USED_IN_PAGE = 8;
const USED_IN_PAGE = 50;
const SHIP_CATEGORY = 6;
const BLUEPRINT_CATEGORY = 9;

/** Whether the Industry tab has anything besides a blueprint's activities. */
function hasIndustry(info: TypeInfo): boolean {
  return info.industry.producedBy.length > 0 || info.industry.reprocessesInto.length > 0 || info.industry.usedInCount > 0;
}

/** The tabs a type has content for, in the client's order: a blueprint
 * leads with Industry, as its info window does in the game. */
export function visibleTabs(info: TypeInfo): TypeInfoTab[] {
  const blueprint = (info.blueprint?.activities.length ?? 0) > 0;
  const tabs: [TypeInfoTab, boolean][] = [
    ["Industry", blueprint],
    ["Description", info.description.length > 0],
    ["Attributes", info.attributes.length > 0 || hasBasics(info)],
    ["Traits", info.traits.length > 0],
    ["Requirements", info.requirements.length > 0],
    ["Variations", info.variationCount > 1],
    ["Used with", info.usedWith !== null && info.usedWith.count > 0],
    ["Industry", !blueprint && hasIndustry(info)],
  ];
  return tabs.filter(([, shown]) => shown).map(([tab]) => tab);
}

/** A load's payload for the current request: `useLoad` keeps the last
 * payload while it waits or refetches, which must not show for another
 * type or an inactive tab. */
function current<T>(load: Loaded<T>, active: boolean): T | null {
  return active && !load.loading && !load.error ? load.data : null;
}

function Tabs({
  tabs,
  active,
  narrow,
  onTab,
}: {
  tabs: TypeInfoTab[];
  active: TypeInfoTab;
  narrow: boolean;
  onTab: (tab: TypeInfoTab) => void;
}) {
  const [moreOpen, setMoreOpen] = useState(false);
  const shown = narrow ? tabs.slice(0, 3) : tabs;
  const hidden = narrow ? tabs.slice(3) : [];
  const tabClass = (selected: boolean) =>
    `h-8 shrink-0 whitespace-nowrap border-b-2 px-2 text-[9px] focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-primary ${
      selected ? "border-primary text-foreground" : "border-transparent text-subtle hover:text-foreground"
    }`;
  return (
    <div className="relative flex h-8 shrink-0 items-end border-b border-border px-2" role="tablist">
      {shown.map((tab) => (
        <button aria-selected={tab === active} className={tabClass(tab === active)} key={tab} onClick={() => onTab(tab)} role="tab" type="button">
          {tab}
        </button>
      ))}
      {hidden.length ? (
        <>
          <button
            aria-expanded={moreOpen}
            aria-haspopup="menu"
            className={`${tabClass(hidden.includes(active))} flex items-center gap-1`}
            onClick={() => setMoreOpen((open) => !open)}
            type="button"
          >
            {hidden.includes(active) ? active : "More"}
            <ChevronDown aria-hidden="true" className="h-2.5 w-2.5" />
          </button>
          {moreOpen ? (
            <div aria-label="More tabs" className="absolute right-2 top-8 z-20 w-[130px] border border-border bg-[#151b23] py-1 shadow-xl" role="menu">
              {hidden.map((tab) => (
                <button
                  className={`h-7 w-full px-2 text-left text-[9px] hover:bg-[#1a222c] ${tab === active ? "text-bright" : "text-foreground"}`}
                  key={tab}
                  onClick={() => {
                    setMoreOpen(false);
                    onTab(tab);
                  }}
                  role="menuitem"
                  type="button"
                >
                  {tab}
                </button>
              ))}
            </div>
          ) : null}
        </>
      ) : null}
    </div>
  );
}

const actionClass = "flex h-6 items-center border border-border px-2 text-[8px] text-muted hover:bg-hover hover:text-foreground";

/** New build of this item from its blueprint (or else its reaction formula),
 * or of what a blueprint or formula itself makes; `null` when nothing does. */
export function planBuildPath(info: TypeInfo): string | null {
  const own = info.blueprint?.activities.find((activity) => activity.kind === "manufacturing" || activity.kind === "reaction");
  if (own) {
    return own.kind === "manufacturing"
      ? `/builds/new?blueprintTypeId=${info.typeId}`
      : `/builds/new?reactionFormulaTypeId=${info.typeId}`;
  }
  const { producedBy } = info.industry;
  const producer = producedBy.find((entry) => entry.kind === "manufacturing") ?? producedBy[0];
  if (!producer) return null;
  return producer.kind === "manufacturing"
    ? `/builds/new?blueprintTypeId=${producer.typeId}`
    : `/builds/new?reactionFormulaTypeId=${producer.typeId}`;
}

/** The owned blueprint a window was opened from: original or copy, runs
 * left, and its research, as under the name in the game. */
function OwnedBlueprintLine({ owned }: { owned: OwnedBlueprint }) {
  const runs =
    owned.kind === "original"
      ? "Original · infinite runs"
      : owned.runs !== null
        ? `Copy · ${owned.runs.toLocaleString("en-US")} ${owned.runs === 1 ? "run" : "runs"} remaining`
        : "Copy";
  const badge = "border border-border px-1.5 font-mono text-[9px] text-foreground";
  return (
    <p className="mt-1 flex flex-wrap items-center gap-1.5 text-[9px] text-muted">
      <span>{runs}</span>
      <span className={badge} title="Material efficiency">
        ME {owned.materialEfficiency}%
      </span>
      <span className={badge} title="Time efficiency">
        TE {owned.timeEfficiency}%
      </span>
    </p>
  );
}

function Header({ info, owned }: { info: TypeInfo; owned: OwnedBlueprint | undefined }) {
  const [copied, setCopied] = useState(false);
  const classification = [info.group?.name, info.category?.name].filter(Boolean).join(" · ");
  const ship = info.category?.id === SHIP_CATEGORY;
  const blueprint = info.category?.id === BLUEPRINT_CATEGORY;
  const plan = planBuildPath(info);
  return (
    <div className="flex shrink-0 gap-3 border-b border-border p-3">
      <TypeIcon name={info.name} size={64} typeId={info.typeId} variation={ship ? "render" : blueprint ? (owned?.kind === "copy" ? "bpc" : "bp") : "icon"} />
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-1">
          <h3 className="truncate text-sm font-semibold text-bright">{info.name}</h3>
          <button
            aria-label={copied ? "Name copied" : `Copy name: ${info.name}`}
            className="grid h-6 w-6 shrink-0 place-items-center text-muted hover:bg-[#1a222c] hover:text-foreground"
            onClick={() => {
              void navigator.clipboard?.writeText(info.name).then(() => setCopied(true));
            }}
            title={copied ? "Copied" : "Copy name"}
            type="button"
          >
            <Copy aria-hidden="true" className="h-[11px] w-[11px]" />
          </button>
        </div>
        {classification ? <p className="text-[9px] text-subtle">{classification}</p> : null}
        {info.price ? (
          <p className="mt-1 font-mono text-[10px] text-foreground" title={formatIskSummary(info.price.bestSell)}>
            {formatIskCompact(info.price.bestSell)} ISK
          </p>
        ) : null}
        {blueprint && owned ? <OwnedBlueprintLine owned={owned} /> : null}
        {info.published || plan ? (
          <div className="mt-2 flex flex-wrap items-center gap-1">
            {info.published ? (
              <Link className={actionClass} to={`/market?${new URLSearchParams({ typeId: String(info.typeId), name: info.name })}`}>
                Open in Market
              </Link>
            ) : null}
            {plan ? (
              <Link className={actionClass} to={plan}>
                Plan a build
              </Link>
            ) : null}
            {info.published ? (
              <AddToShoppingList
                add={() => addShoppingItems([{ typeId: info.typeId, quantity: 1 }])}
                className={actionClass}
                key={info.typeId}
              />
            ) : null}
          </div>
        ) : null}
      </div>
    </div>
  );
}

/** The Type Info window's content (spec §5.2): header, tabs, the tab's section. */
export function TypeInfoWindow({ state, setState, width }: ToolWindowRenderProps<TypeInfoWindowState>) {
  const windows = useToolWindows();
  const entry = currentEntry(state);
  // Requirements check against a character; windows saved when All V / All 0
  // were options count as none.
  const pilot = state.pilot && state.pilot !== "allV" && state.pilot !== "allZero" ? state.pilot : undefined;
  const latest = useRef(state);
  latest.current = state;

  const info = useLoad((signal) => getTypeInfo(entry.typeId, pilot, signal), `${entry.typeId}:${pilot ?? "none"}`);
  const loaded = current(info, true);

  // Name the window (and its dock entry) once the type has loaded.
  useEffect(() => {
    if (!loaded) return;
    const next = rememberLoaded(latest.current, { typeId: loaded.typeId, name: loaded.name, metaGroupId: loaded.metaGroup?.id ?? null });
    if (next !== latest.current) setState(next);
  }, [loaded, setState]);

  const tabs = loaded ? visibleTabs(loaded) : [];
  const active = (tabs.find((tab) => tab === state.tab) ?? tabs[0]) as TypeInfoTab | undefined;

  const variationsLoad = useLoad<MetaGroupList[]>(
    active === "Variations" ? (signal) => getTypeVariations(entry.typeId, signal) : null,
    `v${entry.typeId}`,
  );
  const variations = current(variationsLoad, active === "Variations");
  const usedWithLoad = useLoad<UsedWithView>(
    active === "Used with" ? (signal) => getTypeUsedWith(entry.typeId, signal) : null,
    `w${entry.typeId}`,
  );
  const usedWith = current(usedWithLoad, active === "Used with");
  const blueprint = loaded?.blueprint?.activities.length ? loaded.blueprint : null;
  const usedInActive = active === "Industry" && loaded !== null && loaded.industry.usedInCount > 0;
  const firstUsedInLoad = useLoad<UsedInPage>(
    usedInActive ? (signal) => getTypeUsedIn(entry.typeId, { limit: FIRST_USED_IN_PAGE }, signal) : null,
    `i${entry.typeId}`,
  );
  const firstUsedIn = current(firstUsedInLoad, usedInActive);
  const [usedIn, setUsedIn] = useState<UsedInPage | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);
  useEffect(() => setUsedIn(firstUsedIn), [firstUsedIn]);

  // Skills are checked on Requirements and on a blueprint's activities.
  const skillsActive = active === "Requirements" || (active === "Industry" && blueprint !== null);
  const charactersLoad = useLoad<CharacterRosterEntry[]>(skillsActive ? () => listCharacters() : null, "characters");
  const characters = current(charactersLoad, skillsActive);
  // Only characters whose skills have synced can be checked against.
  const skilled = useMemo(() => characters?.filter((character) => character.totalSp !== null) ?? null, [characters]);

  // Check against the first such character until one is picked.
  useEffect(() => {
    if (!skilled?.length || skilled.some((character) => character.connectionId === pilot)) return;
    setState(withPilot(latest.current, skilled[0].connectionId));
  }, [pilot, setState, skilled]);

  const onOpen: OpenType = (typeId, name, newWindow) => {
    if (newWindow) windows?.open(TYPE_INFO_KIND, newTypeInfoState(typeId, name), { newWindow: true });
    else setState(showType(latest.current, typeId, name));
  };

  async function loadMore() {
    if (!usedIn || usedIn.nextOffset === null) return;
    setLoadingMore(true);
    try {
      const page = await getTypeUsedIn(entry.typeId, { limit: USED_IN_PAGE, offset: usedIn.items.length });
      setUsedIn((current) => (current ? { ...page, items: [...current.items, ...page.items] } : page));
    } finally {
      setLoadingMore(false);
    }
  }

  if (info.error instanceof ApiError && info.error.status === 404) return <NotInStaticData />;
  if (info.errorMessage) return <p className="p-4 text-[10px] text-warning">{info.errorMessage}</p>;
  if (!loaded) return <LoadingRows />;
  const value = loaded;

  let section: ReactNode = <p className="p-4 text-[10px] text-subtle">Nothing more is known about this item.</p>;
  switch (active) {
    case "Description":
      section = <DescriptionSection info={value} onOpen={onOpen} />;
      break;
    case "Attributes":
      section = <AttributesSection info={value} onOpen={onOpen} />;
      break;
    case "Traits":
      section = <TraitsSection info={value} onOpen={onOpen} />;
      break;
    case "Requirements":
      section = (
        <RequirementsSection
          characters={skilled}
          info={value}
          onOpen={onOpen}
          onPilot={(next) => setState(withPilot(latest.current, next))}
          pilot={pilot}
        />
      );
      break;
    case "Variations":
      section = variationsLoad.errorMessage ? (
        <SectionError message={variationsLoad.errorMessage} onRetry={variationsLoad.retry} />
      ) : variations ? (
        <MetaGroupLists currentTypeId={value.typeId} groups={variations} onOpen={onOpen} />
      ) : (
        <LoadingRows />
      );
      break;
    case "Used with":
      section = usedWithLoad.errorMessage ? (
        <SectionError message={usedWithLoad.errorMessage} onRetry={usedWithLoad.retry} />
      ) : usedWith ? (
        <MetaGroupLists groups={usedWith.groups} onOpen={onOpen} />
      ) : (
        <LoadingRows />
      );
      break;
    case "Industry":
      section = (
        <>
          {blueprint ? (
            <BlueprintSection
              activity={state.activity}
              blueprint={blueprint}
              characters={skilled}
              info={value}
              onActivity={(kind) => setState(withActivity(latest.current, kind))}
              onOpen={onOpen}
              onPilot={(next) => setState(withPilot(latest.current, next))}
              pilot={pilot}
            />
          ) : null}
          {!blueprint || hasIndustry(value) ? (
            <IndustrySection info={value} loadingMore={loadingMore} onMore={() => void loadMore()} onOpen={onOpen} usedIn={usedIn} />
          ) : null}
        </>
      );
      break;
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <Header info={value} owned={entry.typeId === value.typeId ? entry.blueprint : undefined} />
      {tabs.length && active ? (
        <Tabs active={active} narrow={width < NARROW_WIDTH} onTab={(tab) => setState(withTab(latest.current, tab))} tabs={tabs} />
      ) : null}
      {/* Keyed so each tab and item starts at the top. */}
      <div className="min-h-0 flex-1 overflow-y-auto" key={`${value.typeId}:${active}`} role="tabpanel">
        {section}
      </div>
    </div>
  );
}
