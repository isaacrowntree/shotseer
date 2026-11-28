// People (ADR 0018): the opt-in, the persons, and the person filter shared by the day, month and
// search views ("Picks with Maria": the views keep their own filters and add `people.matches`).
import { commands, events } from "./bindings";
import type { FaceCard, PeopleStatus_Serialize as PeopleStatus, PersonCard_Serialize as PersonCard } from "./bindings";

export type { FaceCard, PeopleStatus, PersonCard };

class PeopleFeature {
  status = $state<PeopleStatus | null>(null);
  persons = $state<PersonCard[]>([]);
  /** Photos looked at / of how many, while a run is going. */
  progress = $state<[number, number] | null>(null);
  /** The person filter: these persons must all be in a shot (empty: no filter). */
  filter = $state<number[]>([]);
  /** Paths of the photos the filter lets through (null while loading or with no filter). */
  private paths = $state<Set<string> | null>(null);
  private started = false;
  private seq = 0;

  /** Listen for runs and changes; load the status and persons. Safe to call repeatedly. */
  init() {
    if (this.started) return;
    this.started = true;
    events.peopleProgress.listen(({ payload: p }) => { this.progress = p[1] ? p : null; });
    events.peopleChanged.listen(() => this.refresh());
    this.refresh();
  }

  async refresh() {
    try {
      this.status = await commands.peopleStatus();
      this.persons = this.status.enabled ? await commands.peopleList().catch(() => []) : [];
      // Persons merged or forgotten meanwhile leave the filter.
      const ids = new Set(this.persons.map((p) => p.person.id));
      if (this.filter.some((f) => !ids.has(f))) this.setFilter(this.filter.filter((f) => ids.has(f)));
      else if (this.filter.length) this.loadPaths();
    } catch { /* no library yet: People stays empty */ }
  }

  get visible() { return this.persons.filter((p) => !p.person.hidden); }
  name(id: number) {
    const p = this.persons.find((x) => x.person.id === id)?.person;
    return p?.name ?? "Someone";
  }

  setFilter(ids: number[]) {
    this.filter = ids;
    this.loadPaths();
  }
  toggle(id: number) {
    this.setFilter(this.filter.includes(id) ? this.filter.filter((x) => x !== id) : [...this.filter, id]);
  }
  private async loadPaths() {
    const n = ++this.seq;
    if (!this.filter.length) { this.paths = null; return; }
    this.paths = null;
    const got = await commands.peoplePhotos(this.filter).catch(() => [] as string[]);
    if (n === this.seq) this.paths = new Set(got);
  }
  /** Whether a shot passes the person filter (any of its files is a photo with them all). */
  matches(shot: { files: { path: string }[] }) {
    if (!this.filter.length) return true;
    const p = this.paths;
    return !!p && shot.files.some((f) => p.has(f.path));
  }
  /** The filter is on but its photos are still loading. */
  get loading() { return this.filter.length > 0 && this.paths === null; }

  async setup(enabled: boolean, commercial: boolean) {
    this.status = await commands.peopleSetup(enabled, commercial);
    await this.refresh();
  }
  async forgetAll() {
    this.status = await commands.peopleForgetAll();
    this.persons = [];
    this.setFilter([]);
  }
}

export const people = new PeopleFeature();
