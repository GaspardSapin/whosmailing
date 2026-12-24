// Mock backend for `vite --mode mock` and for the component tests (spec docs/specs/02-ui.md section 15).
// A deterministic TypeScript implementation of `Backend` over about 24,000 synthetic messages:
// every axis, drill, filters, search, sorts, `others`, node detail, and the hostile cases (suspicious host,
// clean IDN, impersonation, `[ipv6]`, an `[ipv4]` literal, a hostile label, a 400-char label, id 0).
// It follows the wire contract of section 3.2 and the palette of section 6; it is NOT the reference of the
// contract (the golden files are). Deliberate non-ASCII test data lives here (exempt from the locale scan).
//
// Development switches, from the URL (`?mock=`): `slow` (250 ms per call), `timeout` / `corrupt` / `oom`
// (init fails with that error), `levelerror` (the first level query fails with `internal`), `empty` (no data).
import { BackendFailure, type Backend } from "./backend";
import {
  MOCK_TRASH_ACCOUNT_ID,
  MOCK_TRASH_EMAIL,
  trashScenarioFromUrl,
  trashWantsAccountData,
} from "./trash/mockSwitch";
import type {
  AccountInfo,
  Axis,
  BackendError,
  BackendInfo,
  HostKind,
  LevelResult,
  NodeDetail,
  NodeView,
  OthersBucket,
  Palette,
  PathStep,
  Query,
  SortKey,
  Totals,
  YearBucket,
} from "./types";

export interface MockOptions {
  /** Latency added to every call (default 12 ms; tests pass 0). */
  latencyMs?: number;
  /** Make `init` fail with this error. */
  failInit?: BackendError;
  /** Make every `queryLevel` call from the n-th (1-based) fail with this error, once. */
  failLevelOnce?: { onCall: number; error: BackendError };
  /** Generate no message at all (empty states). */
  empty?: boolean;
  /**
   * Present a scanned account's database instead of the demo data (the Trash move scenarios, `?trash=`): the
   * source is `database` and the account list holds the one connected account of the mock accounts backend.
   */
  accountData?: boolean;
}

// ---- Palette (spec 6) and color mapping -------------------------------------------------------------

const PALETTE: Palette = {
  colors: [
    "#7aa5f1",
    "#75d0c0",
    "#888ff0",
    "#76cf9e",
    "#de7cb2",
    "#e07b75",
    "#b3e25a",
    "#e69750",
    "#a491f3",
    "#75d0e9",
    "#ecc04c",
  ],
  others: "#a8adb7",
  unknown: "#9298a3",
  ink: "#101420",
  inkSecondaryAlpha: 0.85,
};

const MASK64 = (1n << 64n) - 1n;

/** The model's palette slot: SplitMix64 finalizer over FNV-1a 64 of the lowercase UTF-8 bytes, modulo 11. */
function paletteIndex(text: string): number {
  let h = 0xcbf29ce484222325n;
  for (const b of new TextEncoder().encode(text.toLowerCase())) {
    h ^= BigInt(b);
    h = (h * 0x100000001b3n) & MASK64;
  }
  h ^= h >> 30n;
  h = (h * 0xbf58476d1ce4e5b9n) & MASK64;
  h ^= h >> 27n;
  h = (h * 0x94d049bb133111ebn) & MASK64;
  h ^= h >> 31n;
  return Number(h % 11n);
}

function colorOf(text: string): string {
  return PALETTE.colors[paletteIndex(text)] ?? PALETTE.unknown;
}

// ---- Sanitizing (mirrors the bridge: invisible and control chars become U+FFFD, then clip) -----------

const INVISIBLE = /[\p{Cc}\p{Cf}]/gu; // control and format chars (zero-width, bidi marks), as the bridge does

function sanitize(text: string, max = 256): string {
  const clean = text.replace(INVISIBLE, "�");
  const chars = [...clean];
  return chars.length > max ? `${chars.slice(0, max - 1).join("")}…` : clean;
}

// ---- Deterministic data -----------------------------------------------------------------------------

function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const BASE_DOMAINS = (
  "apple.com amazon.com microsoft.com linkedin.com google.com github.com docker.com jetbrains.com " +
  "gitlab.com oracle.com slack.com salesforce.com cisco.com zoom.us amd.com sony.com atlassian.com " +
  "dropbox.com intel.com airbnb.com nvidia.com figma.com cloudflare.com adobe.com python.org uber.com " +
  "hubspot.com mongodb.com notion.so stripe.com lenovo.com twitch.tv scaleway.com medium.com netlify.com " +
  "spotify.com ibm.com tesla.com ovhcloud.com udemy.com asana.com samsung.com nodejs.org hp.com zendesk.com " +
  "paypal.com pagerduty.com protonmail.com twilio.com wix.com digitalocean.com elastic.co apache.org " +
  "youtube.com postman.com meta.com mozilla.org shopify.com workday.com arm.com bitbucket.org " +
  "cloudinary.com redhat.com canva.com trello.com okta.com sentry.io vercel.com heroku.com linear.app " +
  "airtable.com zapier.com mailchimp.com ebay.com booking.com sncf.com orange.fr free.fr ovh.com " +
  "leboncoin.fr fnac.com darty.com decathlon.com ikea.com lemonde.fr bbc.co.uk theguardian.com nytimes.com " +
  "wikipedia.org reddit.com discord.com steampowered.com epicgames.com ubisoft.com netflix.com " +
  "disneyplus.com deezer.com bandcamp.com kickstarter.com patreon.com substack.com coursera.org edx.org " +
  "khanacademy.org duolingo.com strava.com garmin.com fitbit.com revolut.com wise.com boursorama.com"
).split(" ");

const LOCALS = [
  "noreply",
  "news",
  "support",
  "billing",
  "notifications",
  "hello",
  "team",
  "info",
  "no-reply",
];
const SUB_PREFIXES = ["", "", "mail.", "notifications.", "e.", "email."];
const LABELS = ["Inbox", "Receipts", "Newsletters", "Travel", "Work", "Social"];
const HOSTILE_LABEL = "Re‮ceipts​2024"; // RLO and ZWSP: the bridge turns each into U+FFFD
const LONG_LABEL = `Long-${"x".repeat(400)}`;
const FIRST_YEAR = 2011;
const LAST_YEAR = 2026;
const LAST_DAY = Date.UTC(2026, 10, 16) / 86_400_000; // 16 Nov 2026

interface Domain {
  id: number;
  /** Registrable domain, ASCII (Punycode for an IDN). */
  name: string;
  /** Unicode form shown when the host is clean and an IDN. */
  unicode: string | null;
  hostKind: HostKind;
  suspicious: boolean;
  weight: number;
}

interface Sender {
  id: number;
  local: string;
  domain: number;
  sub: number;
  name: string;
  impersonates: boolean;
}

interface Sub {
  id: number;
  host: string;
  domain: number;
}

interface Dataset {
  domains: Domain[]; // index = id - 1
  senders: Sender[]; // index = id - 1
  subs: Sub[]; // index = id - 1
  labels: string[]; // index = id - 1 (id 0 = no label)
  n: number;
  sender: Uint32Array;
  day: Uint32Array;
  size: Uint32Array;
  unread: Uint8Array;
  sent: Uint8Array;
  labelMask: Uint8Array;
  att: Uint8Array; // 0 none, 1 pdf, 2 images, 3 archives, 4 other
  attBytes: Uint32Array;
}

function buildDataset(empty: boolean): Dataset {
  const rnd = mulberry32(20261204);
  const domains: Domain[] = [];
  const addDomain = (name: string, extra: Partial<Domain>, weight: number): Domain => {
    const d: Domain = {
      id: domains.length + 1,
      name,
      unicode: null,
      hostKind: "dns",
      suspicious: false,
      weight,
      ...extra,
    };
    domains.push(d);
    return d;
  };
  BASE_DOMAINS.forEach((name, i) => addDomain(name, {}, 1 / Math.pow(i + 1.5, 0.85)));
  // Hostile and special hosts, weighted so that they show in the treemap.
  addDomain("xn--pple-43d.com", { suspicious: true }, 0.05); // Cyrillic a + "pple.com"
  addDomain("xn--bcher-kva.de", { unicode: "bücher.de" }, 0.04);
  addDomain("xn--sbank-m4a.com.tr", { unicode: "ısbank.com.tr" }, 0.035);
  addDomain("[ipv6]", { hostKind: "ipv6" }, 0.03);
  addDomain("[192.168.0.1]", { hostKind: "ipv4" }, 0.015);
  for (let i = 0; i < 90; i += 1)
    addDomain(`site${i + 1}.example.net`, {}, 0.02 / Math.pow(i + 1, 0.5));

  const subs: Sub[] = [];
  const subIds = new Map<string, number>();
  const senders: Sender[] = [];
  const addSender = (
    local: string,
    d: Domain,
    prefix: string,
    name: string,
    impersonates = false,
  ): void => {
    const host = d.hostKind === "dns" ? `${prefix}${d.name}` : d.name;
    let sub = subIds.get(host);
    if (sub === undefined) {
      sub = subs.length + 1;
      subs.push({ id: sub, host, domain: d.id });
      subIds.set(host, sub);
    }
    senders.push({ id: senders.length + 1, local, domain: d.id, sub, name, impersonates });
  };
  for (const d of domains) {
    const count = d.weight > 0.12 ? 5 : d.weight > 0.05 ? 3 : d.weight > 0.025 ? 2 : 1;
    const brand = d.name.split(".")[0] ?? d.name;
    for (let k = 0; k < count; k += 1) {
      const local = LOCALS[Math.floor(rnd() * LOCALS.length)] ?? "info";
      const prefix = SUB_PREFIXES[Math.floor(rnd() * SUB_PREFIXES.length)] ?? "";
      const name =
        k === 0 && d.id % 7 === 0 ? "" : `${brand.charAt(0).toUpperCase()}${brand.slice(1)}`;
      addSender(local, d, prefix, name);
    }
  }
  const paypal = domains.find((d) => d.name === "paypal.com");
  if (paypal) {
    addSender("billing", paypal, "", "support@paypal.com via Billing", true); // impersonation
  }
  // A sender at the end of the pool is picked by weight like the others (see `pickSender`).
  const bySenderWeight = senders.map((s) => (domains[s.domain - 1]?.weight ?? 0) / 2);
  const total = bySenderWeight.reduce((a, b) => a + b, 0);
  const cumulative: number[] = [];
  bySenderWeight.reduce((acc, w, i) => {
    cumulative[i] = acc + w;
    return acc + w;
  }, 0);
  const pickSender = (): number => {
    const x = rnd() * total;
    let lo = 0;
    let hi = cumulative.length - 1;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if ((cumulative[mid] ?? 0) < x) lo = mid + 1;
      else hi = mid;
    }
    return lo + 1;
  };

  const n = empty ? 0 : 24_000;
  const ds: Dataset = {
    domains,
    senders,
    subs,
    labels: [...LABELS, HOSTILE_LABEL, LONG_LABEL].map((l) => sanitize(l)),
    n,
    sender: new Uint32Array(n),
    day: new Uint32Array(n),
    size: new Uint32Array(n),
    unread: new Uint8Array(n),
    sent: new Uint8Array(n),
    labelMask: new Uint8Array(n),
    att: new Uint8Array(n),
    attBytes: new Uint32Array(n),
  };
  for (let i = 0; i < n; i += 1) {
    // Id 0 (unknown party) for about 1.5 % of the messages.
    ds.sender[i] = rnd() < 0.015 ? 0 : pickSender();
    // Years skewed to the recent ones.
    const year = FIRST_YEAR + Math.floor((LAST_YEAR - FIRST_YEAR + 1) * Math.pow(rnd(), 0.6));
    const start = Date.UTC(Math.min(year, LAST_YEAR), 0, 1) / 86_400_000;
    ds.day[i] = Math.min(LAST_DAY, start + Math.floor(rnd() * 365));
    ds.size[i] = Math.floor(2_000 + Math.pow(rnd(), 3.2) * 900_000);
    ds.unread[i] = rnd() < 0.18 ? 1 : 0;
    ds.sent[i] = rnd() < 0.08 ? 1 : 0;
    const r = rnd();
    ds.labelMask[i] =
      r < 0.55
        ? 1
        : r < 0.7
          ? 3
          : r < 0.8
            ? 4
            : r < 0.88
              ? 8
              : r < 0.92
                ? 16
                : r < 0.95
                  ? 32
                  : r < 0.97
                    ? 64
                    : 0;
    // Bit 0 = Inbox ... bit 5 = Social, bit 6 = the hostile label, bit 7 = the long label.
    if (rnd() < 0.003) ds.labelMask[i] = (ds.labelMask[i] ?? 0) | 128;
    const a = rnd();
    ds.att[i] = a < 0.7 ? 0 : a < 0.85 ? 1 : a < 0.93 ? 2 : a < 0.97 ? 3 : 4;
    ds.attBytes[i] = ds.att[i] === 0 ? 0 : Math.floor((ds.size[i] ?? 0) * 0.8);
  }
  return ds;
}

// ---- The query engine -------------------------------------------------------------------------------

const GENERATION = 1;
const MAX_LIMIT = 500;
const NO_DAY = 4294967295;

function fail(
  code: string,
  message: string,
  details: BackendError["details"] = null,
): BackendFailure {
  return new BackendFailure({ code, message, details });
}

function validate(q: Query): void {
  if (q.groupBy.length === 0) throw fail("emptyGroupBy", "groupBy is empty");
  if (new Set(q.groupBy).size !== q.groupBy.length) throw fail("duplicateAxis", "duplicate axis");
  const msg = q.groupBy.indexOf("message");
  if (msg !== -1 && msg !== q.groupBy.length - 1)
    throw fail("messageNotLast", "message must be last");
  if (q.path.length >= q.groupBy.length) throw fail("pathTooDeep", "path too deep");
  q.path.forEach((step, i) => {
    if (step.axis !== q.groupBy[i]) throw fail("pathAxisMismatch", "path does not match groupBy");
  });
  if (q.generation !== null && q.generation !== GENERATION) throw fail("staleGeneration", "stale");
}

interface Agg {
  count: number;
  bytes: number;
  unread: number;
  first: number;
  last: number;
}

class MockEngine {
  constructor(private readonly d: Dataset) {}

  /** Group keys of a row on an axis (the label axis is multi-membership). */
  private keysOf(axis: Axis, row: number): number[] {
    const d = this.d;
    const s = d.sender[row] ?? 0;
    const sender = s === 0 ? undefined : d.senders[s - 1];
    switch (axis) {
      case "domain":
        return [sender?.domain ?? 0];
      case "sender":
        return [s];
      case "subdomain":
        return [sender?.sub ?? 0];
      case "year":
        return [new Date((d.day[row] ?? 0) * 86_400_000).getUTCFullYear()];
      case "message":
        return [row];
      case "label": {
        const mask = d.labelMask[row] ?? 0;
        if (mask === 0) return [0];
        const out: number[] = [];
        for (let b = 0; b < 8; b += 1) if (mask & (1 << b)) out.push(b + 1);
        return out;
      }
    }
  }

  private keyExists(axis: Axis, key: number): boolean {
    const d = this.d;
    switch (axis) {
      case "domain":
        return key >= 0 && key <= d.domains.length;
      case "sender":
        return key >= 0 && key <= d.senders.length;
      case "subdomain":
        return key >= 0 && key <= d.subs.length;
      case "year":
        return key >= FIRST_YEAR && key <= LAST_YEAR;
      case "label":
        return key >= 0 && key <= d.labels.length;
      case "message":
        return key >= 0 && key < d.n;
    }
  }

  /** Rows that pass the filters and the path. */
  private rows(q: Query): number[] {
    const d = this.d;
    for (const step of q.path) {
      if (step.axis === "message") throw fail("pathAxisMismatch", "message in path");
      if (!this.keyExists(step.axis, step.key)) throw fail("unknownKey", "unknown key");
    }
    const out: number[] = [];
    const sources = q.sources;
    for (let i = 0; i < d.n; i += 1) {
      if (sources.length > 0 && !sources.includes(0)) continue;
      if (q.box === "sent" && d.sent[i] !== 1) continue;
      if (q.box === "received" && d.sent[i] === 1) continue;
      if (q.read === "unread" && d.unread[i] !== 1) continue;
      if (q.read === "read" && d.unread[i] === 1) continue;
      let ok = true;
      for (const step of q.path) {
        if (!this.keysOf(step.axis, i).includes(step.key)) {
          ok = false;
          break;
        }
      }
      if (ok) out.push(i);
    }
    return out;
  }

  private groupLabel(
    axis: Axis,
    key: number,
  ): { label: string; sublabel: string | null; host: string } {
    const d = this.d;
    switch (axis) {
      case "domain": {
        const dom = key === 0 ? undefined : d.domains[key - 1];
        return { label: dom?.name ?? "", sublabel: null, host: dom?.name ?? "" };
      }
      case "subdomain": {
        const sub = key === 0 ? undefined : d.subs[key - 1];
        return {
          label: sub?.host ?? "",
          sublabel: sub ? (d.domains[sub.domain - 1]?.name ?? null) : null,
          host: sub?.host ?? "",
        };
      }
      case "sender":
      case "message": {
        const s = axis === "sender" ? key : (d.sender[key] ?? 0);
        const sender = s === 0 ? undefined : d.senders[s - 1];
        if (!sender) return { label: "", sublabel: null, host: "" };
        const dom = d.domains[sender.domain - 1];
        const host =
          dom?.hostKind === "dns" ? (d.subs[sender.sub - 1]?.host ?? "") : (dom?.name ?? "");
        return {
          label: sanitize(`${sender.local}@${host}`),
          sublabel:
            axis === "message"
              ? isoDay(d.day[key] ?? 0)
              : sender.name === ""
                ? null
                : sanitize(sender.name),
          host,
        };
      }
      case "year":
        return { label: String(key), sublabel: null, host: "" };
      case "label":
        return { label: key === 0 ? "" : (d.labels[key - 1] ?? ""), sublabel: null, host: "" };
    }
  }

  nodeView(axis: Axis, key: number, a: Agg, drillable: boolean): NodeView {
    const d = this.d;
    const { label, sublabel } = this.groupLabel(axis, key);
    // The sender record decides the domain of a sender or message node.
    const senderRec =
      axis === "sender"
        ? d.senders[key - 1]
        : axis === "message"
          ? d.senders[(d.sender[key] ?? 0) - 1]
          : undefined;
    let domain: Domain | undefined;
    if (axis === "domain") domain = key === 0 ? undefined : d.domains[key - 1];
    else if (axis === "subdomain")
      domain = key === 0 ? undefined : d.domains[(d.subs[key - 1]?.domain ?? 0) - 1];
    else if (senderRec) domain = d.domains[senderRec.domain - 1];
    const hasHost =
      (axis === "domain" || axis === "subdomain" || axis === "sender" || axis === "message") &&
      label !== "";
    const hostKind: HostKind = !hasHost ? "none" : (domain?.hostKind ?? "dns");
    const suspicious = hasHost && hostKind === "dns" && (domain?.suspicious ?? false);
    let displayLabel = label;
    if (hasHost && hostKind === "dns" && !suspicious && domain?.unicode) {
      displayLabel = label.replace(domain.name, domain.unicode);
    }
    let color: string;
    if (axis === "year" || axis === "label")
      color = key === 0 && axis === "label" ? PALETTE.unknown : colorOf(label);
    else color = domain ? colorOf(domain.name) : PALETTE.unknown;
    return {
      key,
      axis,
      label,
      displayLabel,
      sublabel,
      hostKind,
      suspicious,
      impersonates: axis === "sender" && (senderRec?.impersonates ?? false),
      count: a.count,
      bytes: a.bytes,
      unread: a.unread,
      firstDay: a.count === 0 ? NO_DAY : a.first,
      lastDay: a.count === 0 ? 0 : a.last,
      color,
      drillable,
    };
  }

  private aggregate(rows: number[], axis: Axis): Map<number, Agg> {
    const d = this.d;
    const groups = new Map<number, Agg>();
    for (const row of rows) {
      const day = d.day[row] ?? 0;
      for (const key of this.keysOf(axis, row)) {
        let g = groups.get(key);
        if (!g) {
          g = { count: 0, bytes: 0, unread: 0, first: day, last: day };
          groups.set(key, g);
        }
        g.count += 1;
        g.bytes += d.size[row] ?? 0;
        g.unread += d.unread[row] ?? 0;
        if (day < g.first) g.first = day;
        if (day > g.last) g.last = day;
      }
    }
    return groups;
  }

  queryLevel(q: Query): LevelResult {
    validate(q);
    const axis = q.groupBy[q.path.length] ?? "domain";
    const rows = this.rows(q);
    const totals = totalsOf(this.d, rows);
    const groups = this.aggregate(rows, axis);
    const drillable = q.path.length + 1 < q.groupBy.length;
    let views = [...groups].map(([key, a]) => this.nodeView(axis, key, a, drillable));
    const needle = (q.search ?? "").trim().toLowerCase();
    if (needle !== "") {
      views = views.filter(
        (v) =>
          v.label.toLowerCase().includes(needle) || v.displayLabel.toLowerCase().includes(needle),
      );
    }
    const dir = q.descending ? -1 : 1;
    views.sort((x, y) => dir * compareBy(q.sort, q.surface, x, y) || x.key - y.key);
    const limit = Math.max(1, Math.min(MAX_LIMIT, Math.floor(q.limit)));
    const nodes = views.slice(0, limit);
    const rest = views.slice(limit);
    const others: OthersBucket | null =
      rest.length === 0
        ? null
        : {
            groups: rest.length,
            count: rest.reduce((s, v) => s + v.count, 0),
            bytes: rest.reduce((s, v) => s + v.bytes, 0),
            unread: rest.reduce((s, v) => s + v.unread, 0),
          };
    return {
      generation: GENERATION,
      axis,
      depth: q.path.length,
      nodes,
      others,
      totals,
      groupCount: views.length,
      multiMembership: axis === "label",
      elapsedUs: 0,
    };
  }

  nodeDetail(q: Query, node: PathStep): NodeDetail {
    validate(q);
    const level = q.groupBy[q.path.length];
    if (node.axis !== level) throw fail("pathAxisMismatch", "node axis is not the level axis");
    if (node.axis === "message" && q.generation === null)
      throw fail("missingGeneration", "generation required");
    if (!this.keyExists(node.axis, node.key)) throw fail("unknownKey", "unknown key");
    const rows = this.rows(q);
    const inNode = rows.filter((r) => this.keysOf(node.axis, r).includes(node.key));
    if (inNode.length === 0 && node.key !== 0)
      throw fail("unknownKey", "no such group in this level");
    const d = this.d;
    const agg = this.aggregate(inNode, node.axis).get(node.key) ?? {
      count: 0,
      bytes: 0,
      unread: 0,
      first: NO_DAY,
      last: 0,
    };
    const view = this.nodeView(node.axis, node.key, agg, q.path.length + 1 < q.groupBy.length);
    const totals = totalsOf(d, rows);
    const share =
      q.surface === "size"
        ? agg.bytes / Math.max(1, totals.bytes)
        : agg.count / Math.max(1, totals.count);

    const years = this.aggregate(inNode, "year");
    const ys = [...years.keys()].sort((a, b) => a - b);
    const firstYear = ys[0] ?? 0;
    const lastYear = ys[ys.length - 1] ?? 0;
    const perYear: YearBucket[] = [];
    for (let y = firstYear; firstYear > 0 && y <= lastYear; y += 1) {
      const a = years.get(y);
      perYear.push({ year: y, count: a?.count ?? 0, bytes: a?.bytes ?? 0 });
    }

    let topSenders: NodeView[] = [];
    if (node.axis !== "sender" && node.axis !== "message") {
      const bySender = this.aggregate(inNode, "sender");
      topSenders = [...bySender]
        .map(([key, a]) => this.nodeView("sender", key, a, false))
        .sort((x, y) => y.bytes - x.bytes || x.key - y.key)
        .slice(0, 5);
    }

    const att = { scanned: inNode.length, withAttachments: 0, ...emptyAttach() };
    for (const r of inNode) {
      const kind = d.att[r] ?? 0;
      if (kind === 0) continue;
      att.withAttachments += 1;
      const bucket = [att.other, att.pdf, att.images, att.archives, att.other][kind] ?? att.other;
      bucket.count += 1;
      bucket.bytes += d.attBytes[r] ?? 0;
    }
    // The `[ipv6]` group stands for "not scanned" (spec 9.4 state).
    if (view.hostKind === "ipv6") att.scanned = 0;
    return {
      node: view,
      shareOfLevel: share,
      firstYear,
      lastYear,
      perYear,
      topSenders,
      attachments: att,
    };
  }
}

function emptyAttach(): Pick<NodeDetail["attachments"], "pdf" | "images" | "archives" | "other"> {
  return {
    pdf: { count: 0, bytes: 0 },
    images: { count: 0, bytes: 0 },
    archives: { count: 0, bytes: 0 },
    other: { count: 0, bytes: 0 },
  };
}

function isoDay(day: number): string {
  return new Date(day * 86_400_000).toISOString().slice(0, 10);
}

function totalsOf(d: Dataset, rows: number[]): Totals {
  let bytes = 0;
  let unread = 0;
  for (const r of rows) {
    bytes += d.size[r] ?? 0;
    unread += d.unread[r] ?? 0;
  }
  return { count: rows.length, bytes, unread };
}

function compareBy(sort: SortKey, surface: Query["surface"], x: NodeView, y: NodeView): number {
  switch (sort) {
    case "surface":
      return surface === "size" ? x.bytes - y.bytes : x.count - y.count;
    case "count":
      return x.count - y.count;
    case "bytes":
      return x.bytes - y.bytes;
    case "lastDate":
      return x.lastDay - y.lastDay;
    case "label":
      return x.displayLabel.localeCompare(y.displayLabel, "en");
  }
}

// ---- The Backend ------------------------------------------------------------------------------------

function optionsFromUrl(): MockOptions {
  if (typeof location === "undefined") return {};
  const mode = new URLSearchParams(location.search).get("mock");
  const err = (code: string, details: BackendError["details"] = null): BackendError => ({
    code,
    message: `mock ${code}`,
    details,
  });
  switch (mode) {
    case "slow":
      return { latencyMs: 250 };
    case "timeout":
      return { failInit: err("timeout", { secs: 10 }) };
    case "corrupt":
      return { failInit: err("corrupt") };
    case "oom":
      return { failInit: err("outOfMemory") };
    case "levelerror":
      return { failLevelOnce: { onCall: 2, error: err("internal") } };
    case "empty":
      return { empty: true };
    default:
      return {};
  }
}

/** The mock backend. `options` are for tests; the dev server reads `?mock=` from the URL. */
export async function createMockBackend(options?: MockOptions): Promise<Backend> {
  const opts = options ?? {
    ...optionsFromUrl(),
    accountData: trashWantsAccountData(trashScenarioFromUrl()),
  };
  const latency = opts.latencyMs ?? 12;
  let engine: MockEngine | null = null;
  let levelCalls = 0;
  let failInitOnce = opts.failInit;

  const wait = (): Promise<void> =>
    latency > 0 ? new Promise((resolve) => setTimeout(resolve, latency)) : Promise.resolve();
  const need = (): MockEngine => {
    if (engine === null) throw fail("notInitialized", "init first");
    return engine;
  };

  return {
    mode: "mock",
    async init(): Promise<BackendInfo> {
      const t0 = performance.now();
      await wait();
      if (failInitOnce) {
        const error = failInitOnce;
        failInitOnce = undefined; // Retry then succeeds, so the retry screen can be exercised.
        throw new BackendFailure(error);
      }
      const dataset = buildDataset(opts.empty === true);
      engine = new MockEngine(dataset);
      const accountData = opts.accountData === true;
      const accounts: AccountInfo[] = accountData
        ? [{ id: MOCK_TRASH_ACCOUNT_ID, email: MOCK_TRASH_EMAIL, sources: [0] }]
        : [{ id: 0, email: "demo@gmail.com", sources: [0] }];
      return {
        mode: "wasm",
        version: "mock",
        source: accountData
          ? { kind: "database", file: "whosmailing.db", schemaVersion: 1 }
          : { kind: "demo", count: dataset.n, seed: "20261204" },
        stats: {
          rows: dataset.n,
          liveRows: dataset.n,
          bytes: dataset.size.reduce((a, b) => a + b, 0),
          unread: dataset.unread.reduce((a, b) => a + b, 0),
          addresses: dataset.senders.length,
          domains: dataset.domains.length,
          hosts: dataset.subs.length,
          labels: dataset.labels.length,
          labelSets: 3,
          sources: 1,
          generation: GENERATION,
        },
        accounts,
        palette: PALETTE,
        loadMs: Math.round(performance.now() - t0),
      };
    },
    async queryLevel(query: Query): Promise<LevelResult> {
      await wait();
      levelCalls += 1;
      const planned = opts.failLevelOnce;
      if (planned && levelCalls === planned.onCall) throw new BackendFailure(planned.error);
      return need().queryLevel(query);
    },
    async nodeDetail(query: Query, node: PathStep): Promise<NodeDetail> {
      await wait();
      return need().nodeDetail(query, node);
    },
    dispose(): void {
      engine = null;
    },
  };
}
