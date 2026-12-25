import { loadRust } from "./rust";
import type { Attachment } from "./attachments";

export type OutgoingInput = {
  id: string;
  agentId: string;

  text: string;
  mode: "steer" | "queue";
  attachments?: Attachment[];

  status: "sending" | "unconfirmed" | "failed" | "accepted";
  error: string;
};

type Outbox = {
  list(agent: string): string;
  submit(agent: string, text: string, mode: string, files: string): void;
  retry(id: string): void;
  ack(agent: string, ids: string[]): void;
  flush(): void;
  free(): void;
};

// The native queue owns the requests, receipt state and account storage.
// This view only bridges subscription and connection events to React.
export class InputDelivery {
  private outbox?: Outbox;
  private generation = 0;
  private version = 0;
  private listeners = new Set<() => void>();
  account = "";

  constructor(private event: (type: string) => void) {}

  setAccount(account: string) {
    if (this.account === account) return;
    this.account = account;
    this.generation++;
    this.outbox?.free();
    this.outbox = undefined;
    this.changed();
  }

  private changed() {
    this.version++;
    this.listeners.forEach((listener) => listener());
  }

  private async open() {
    const generation = this.generation;
    const rust = await loadRust();
    if (generation !== this.generation) return;
    return (this.outbox ??= new rust.Outbox(this.account, (type: string) => {
      if (generation !== this.generation) return;
      this.changed();
      this.event(type);
    }) as Outbox);
  }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  snapshot = () => this.version;

  forAgent = (id: string): OutgoingInput[] =>
    this.outbox ? JSON.parse(this.outbox.list(id)) : [];

  async submit(
    agent: string,
    text: string,
    mode: "steer" | "queue",
    files: Attachment[] = [],
  ) {
    const queue = this.outbox ?? (await this.open());
    if (!queue || queue !== this.outbox) return false;
    try {
      queue.submit(agent, text, mode, JSON.stringify(files));
      return true;
    } catch (error) {
      throw new Error(String(error));
    }
  }

  flush = () => {
    void this.open()
      .then((queue) => {
        if (queue && queue === this.outbox) {
          queue.flush();
          this.changed();
        }
      })
      .catch(() => {
        /* An explicit send reports module errors. */
      });
  };

  acknowledge(agent: string, ids: string[]) {
    this.outbox?.ack(agent, ids);
  }
  retry = (id: string) => this.outbox?.retry(id);
}
