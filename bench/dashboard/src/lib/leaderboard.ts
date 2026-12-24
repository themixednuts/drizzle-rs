import {
	DB_PROFILE_ORDER,
	dbProfile,
	dbProfileNote,
	familyLabel,
	isDrizzleRsTarget,
	isDrizzleTarget,
	isInProcessCache,
	targetFamily,
} from './target-display';
import type { TargetMeta } from './types';

/** Minimum shape a row needs to be grouped and baselined. */
export interface RankableTarget {
	target_id: string;
	group?: string;
	run_id: string;
	runner_os: string;
	target_meta: TargetMeta;
}

export interface TargetGroup<T> {
	key: string;
	label: string;
	/** Extra prose rendered under the group heading. */
	note: string | null;
	/**
	 * False for groups that are not comparable to SQL round-trip targets
	 * (currently in-process caches). Those keep their own numbering.
	 */
	ranked: boolean;
	rows: T[];
	/** Drizzle row inside this group, used as the "vs ours" baseline. Null when absent. */
	baseline: T | null;
	/** Distinct `os / run_id` shards contributing rows to this group. */
	shards: { os: string; run_id: string }[];
}

const CACHE_GROUP_KEY = 'in-process-cache';
const CACHE_GROUP_LABEL = 'in-process cache';
const CACHE_GROUP_NOTE =
	'These targets answer from a replicated in-process cache rather than crossing a database boundary.';

/**
 * Split rows into sections, one per comparison group plus one for in-process caches.
 *
 * A comparison group is usually a database, but not always: `sqlite` and `sqlite-ts` are the same
 * engine on different runtimes. Each section's baseline comes from its own rows, so a Bun row is
 * measured against drizzle-orm on Bun rather than drizzle-rs on Rust. A section with no drizzle
 * target has a null baseline. Rows are sorted first, so the baseline is the best drizzle row.
 *
 * This is `/compare`'s layout, and only `/compare`'s. That page exists to put chosen numbers side
 * by side on a chosen metric, which is exactly where an unlabelled adjacency between an
 * embedded-file engine and a TCP database is most likely to be read as a like-for-like result — so
 * there the split stays, along with the amber callout above it.
 *
 * The ranking does not use this. It is one global table whose rows each carry their own database and
 * machine; see `RankingRow`.
 */
export function groupTargets<T extends RankableTarget>(
	rows: readonly T[],
	compare: (a: T, b: T) => number,
): TargetGroup<T>[] {
	const byFamily = new Map<string, T[]>();
	const cached: T[] = [];

	for (const row of rows) {
		if (isInProcessCache(row.target_meta)) {
			cached.push(row);
			continue;
		}
		const family = targetFamily(row);
		const bucket = byFamily.get(family);
		if (bucket) bucket.push(row);
		else byFamily.set(family, [row]);
	}

	const engineOrder = (bucket: T[]) => DB_PROFILE_ORDER.indexOf(dbProfile(bucket[0]));
	const ordered = [...byFamily].sort(
		([a, aRows], [b, bRows]) => engineOrder(aRows) - engineOrder(bRows) || a.localeCompare(b),
	);

	const groups: TargetGroup<T>[] = [];
	for (const [family, bucket] of ordered) {
		const sorted = [...bucket].sort(compare);
		groups.push({
			key: family,
			label: familyLabel(family),
			note: dbProfileNote(dbProfile(bucket[0])),
			ranked: true,
			rows: sorted,
			baseline: pickBaseline(sorted),
			shards: shardsOf(sorted),
		});
	}

	if (cached.length > 0) {
		const sorted = [...cached].sort(compare);
		groups.push({
			key: CACHE_GROUP_KEY,
			label: CACHE_GROUP_LABEL,
			note: CACHE_GROUP_NOTE,
			ranked: false,
			rows: sorted,
			baseline: null,
			shards: shardsOf(sorted),
		});
	}

	return groups;
}

/** Prefer a drizzle-rs row, then any drizzle row. Null when this family has no drizzle target. */
export function pickBaseline<T extends RankableTarget>(rows: readonly T[]): T | null {
	return (
		rows.find((row) => isDrizzleRsTarget(row)) ?? rows.find((row) => isDrizzleTarget(row)) ?? null
	);
}

function shardsOf<T extends RankableTarget>(rows: readonly T[]): { os: string; run_id: string }[] {
	const seen = new Map<string, { os: string; run_id: string }>();
	for (const row of rows) {
		const key = `${row.runner_os}@${row.run_id}`;
		if (!seen.has(key)) seen.set(key, { os: row.runner_os, run_id: row.run_id });
	}
	return [...seen.values()];
}

/**
 * How this row compares to the reference it is measured against.
 *
 * ONE convention, everywhere in the app: **the number belongs to the row it is printed on, and
 * positive means this row is better than the reference.** A row showing `-0.2%` is 0.2% worse than
 * the reference; a row showing `+12%` is 12% better.
 *
 * This used to be computed the other way round — `(reference - row) / row`, "how far ahead drizzle
 * is" — while being printed on the row under a column headed "vs drizzle-rs". The arithmetic was
 * right and the reading was backwards: a target measured at 468 rps against drizzle's 469 rendered
 * `+0.3%` on its own row, which every reader takes to mean "this one is faster". It is slower.
 *
 * Because "better" differs by metric, the sign is normalised here rather than at each call site:
 * for higher-is-better metrics (throughput) that is `(row - ref) / ref`; for lower-is-better ones
 * (latency, cpu, memory, errors) the subtraction flips, so a faster row is still positive. That
 * keeps the sign, the arrow and the sentence in the tooltip from ever disagreeing.
 */
export function rowDelta(
	rowValue: number,
	reference: number,
	higherIsBetter: boolean,
): number | null {
	if (!Number.isFinite(rowValue) || !Number.isFinite(reference) || reference === 0) return null;
	const raw = (rowValue - reference) / reference;
	return higherIsBetter ? raw : -raw;
}

/** Which way a delta points. Rendered as an arrow and a sign, not colour alone. */
export type DeltaDirection = 'up' | 'down' | 'flat';

/** `up` means this row is better than its reference; `down` means worse. */
export function deltaDirection(delta: number | null): DeltaDirection {
	if (delta === null) return 'flat';
	if (Math.abs(delta) < 0.005) return 'flat';
	return delta > 0 ? 'up' : 'down';
}

/**
 * The delta as a sentence, so the plain-language reading can never contradict the sign.
 *
 * `better`/`worse` wording is metric-specific because "more" is good for throughput and bad for
 * latency — the caller supplies the pair of words that fit its metric.
 */
export function deltaSentence(
	delta: number,
	subject: string,
	reference: string,
	words: { better: string; worse: string },
): string {
	const pct = Math.abs(delta * 100).toFixed(1);
	if (Math.abs(delta) < 0.005) return `${subject} matches ${reference}`;
	return delta > 0
		? `${subject} is ${pct}% ${words.better} than ${reference}`
		: `${subject} is ${pct}% ${words.worse} than ${reference}`;
}
