/**
 * Jasmine Cloud rates. One place, so the cards, the calculator and the dashboard
 * can't disagree. Must match cloud/gateway/src/config.mjs, which does the billing.
 */
export const RATES = {
  vcpuHour: 0.0045,
  gibHour: 0.0015,
  storageGibMonth: 0.05,
  /** One-time, per account, no card needed. */
  trialCredit: 2,
  topUps: [10, 25, 100],
};
/** The machine the headline price is quoted for. */
export const STD = { vcpus: 4, gib: 8 };
export const stdHour = () => STD.vcpus * RATES.vcpuHour + STD.gib * RATES.gibHour;

/**
 * Cloud is open once the gateway URL is configured (the same switch the dashboard uses). Until then every page
 * says early access and points at the request form, so nothing promises a service that isn't running.
 */
export const CLOUD_OPEN = Boolean(process.env.NEXT_PUBLIC_CLOUD_API);
/**
 * Community beta: Cloud is open but free (the gateway runs with JASMINE_FREE=1, so there is no credit, no top-ups
 * and trial limits for everyone). Prices are still shown as what paid plans will cost.
 */
export const CLOUD_FREE = CLOUD_OPEN && process.env.NEXT_PUBLIC_CLOUD_FREE === "1";
/** Pick the copy for the current Cloud state. Without a `free` variant the community beta uses the open copy. */
export const cloudCopy = (open: string, waitlist: string, free?: string) => (CLOUD_FREE && free !== undefined ? free : CLOUD_OPEN ? open : waitlist);
/** "Jasmine Cloud{CLOUD_IS} $0.030 an hour": the verb for the headline price in each state. */
export const CLOUD_IS = CLOUD_FREE ? " (free during the community beta) will be" : CLOUD_OPEN ? " is" : " (early access) will be";
export const CLOUD_CTA = { href: "/login?mode=signup&next=/dashboard", label: CLOUD_FREE ? "Get a free API key" : CLOUD_OPEN ? "Get an API key" : "Request Cloud access" };

export const usd = (n: number, digits = 2) => `$${n.toLocaleString("en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits })}`;
