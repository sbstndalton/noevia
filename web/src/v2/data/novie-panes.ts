// What stands beside the talk with Novie (on a phone: over it, or in its place): one thing at a time. Each has a store of its own that says whether it is open; whichever opens closes
// the one that was. A further one only has to be added to the list where they are made (novie-tab.ts).
export interface Pane<Name extends string = string> { name: Name; subscribe: (changed: () => void) => () => void; open: () => boolean; shut: () => void }

export class OnePane<Name extends string> {
  private was: Name | null = null;
  constructor(private readonly panes: readonly Pane<Name>[]) { for (const p of panes) p.subscribe(() => this.look()); }
  /** What stands there now. */
  now(): Name | null { return this.was; }
  shut(): void { for (const p of this.panes) if (p.open()) p.shut(); }
  private look(): void {
    const open = this.panes.filter((p) => p.open()), came = open.find((p) => p.name !== this.was) ?? open[0];
    this.was = came?.name ?? null;
    for (const p of open) if (p !== came) p.shut();
  }
}
