import type { IndustryJob } from "../../api/characters";
import type { InventedCopy } from "../../api/invention";

/** What an Invention ticket's finished jobs yielded, summed over the jobs
 * whose outcome the Jobs history has reported. */
export interface InventionJobOutcome {
  jobs: number;
  attempts: number;
  copies: number;
}

export function inventionJobOutcome(jobs: IndustryJob[]): InventionJobOutcome | null {
  const finished = jobs.filter((job) => job.successfulRuns != null);
  if (finished.length === 0) return null;
  return {
    jobs: finished.length,
    attempts: finished.reduce((total, job) => total + job.runs, 0),
    copies: finished.reduce((total, job) => total + (job.successfulRuns ?? 0), 0),
  };
}

export function formatCopy(copy: InventedCopy): string {
  return `ME ${copy.materialEfficiency} · TE ${copy.timeEfficiency} · ${copy.runs.toLocaleString()} runs`;
}

export function formatSuccessRate(copies: number, attempts: number): string {
  return `${(attempts > 0 ? (copies / attempts) * 100 : 0).toFixed(1)}%`;
}
