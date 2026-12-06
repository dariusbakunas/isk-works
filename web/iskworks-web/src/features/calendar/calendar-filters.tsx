import { CharacterFilter } from "../../components/character-filter";
import type { CalendarTimezone } from "./calendar-dates";
import type { CalendarTypeFilter } from "./calendar-url-state";

export interface CalendarCharacterOption {
  connectionId: string;
  eveCharacterId: number;
  characterName: string;
  /** Has not granted the calendar scope, so none of its events show. */
  calendarScopeMissing?: boolean;
}

export function CalendarFilters({
  characters,
  onCharactersChange,
  onTimezoneChange,
  onTypeChange,
  selectedCharacterIds,
  timezone,
  type,
}: {
  characters: CalendarCharacterOption[];
  onCharactersChange: (connectionIds: string[]) => void;
  onTimezoneChange: (timezone: CalendarTimezone) => void;
  onTypeChange: (type: CalendarTypeFilter) => void;
  selectedCharacterIds: string[];
  timezone: CalendarTimezone;
  type: CalendarTypeFilter;
}) {
  return (
    <div className="iw-calendar-filters flex flex-wrap items-center gap-2">
      <Segment
        label="Milestone type"
        onChange={onTypeChange}
        options={[
          ["all", "All", "All milestone types"],
          ["industry", "Industry", "Industry milestones"],
          ["skill", "Skills", "Skill milestones"],
          ["planetary", "Planetary", "Planetary timers"],
          ["event", "Events", "In-game calendar events"],
          ["custom", "Custom", "Custom entries"],
        ]}
        value={type}
      />
      <CharacterFilter
        characters={characters.map(({ connectionId, characterName, calendarScopeMissing }) => ({
          connectionId,
          characterName,
          note: calendarScopeMissing ? "No calendar access" : undefined,
        }))}
        onChange={onCharactersChange}
        selected={selectedCharacterIds}
      />
      <Segment
        label="Timezone"
        onChange={onTimezoneChange}
        options={[["eve", "EVE", "EVE time"], ["local", "Local", "Local time"]]}
        value={timezone}
      />
    </div>
  );
}

export function Segment<T extends string>({ label, onChange, options, value }: {
  label: string;
  onChange: (value: T) => void;
  options: readonly (readonly [T, string, string])[];
  value: T;
}) {
  return (
    <div aria-label={label} className="iw-calendar-segment" role="group">
      {options.map(([option, text, accessibleLabel]) => (
        <button aria-label={accessibleLabel} aria-pressed={option === value} key={option} onClick={() => onChange(option)} type="button">{text}</button>
      ))}
    </div>
  );
}
