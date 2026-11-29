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
/** Pick the copy for the current Cloud state. */
export const cloudCopy = (open: string, waitlist: string) => (CLOUD_OPEN ? open : waitlist);
export const CLOUD_CTA = { href: "/login?mode=signup&next=/dashboard", label: CLOUD_OPEN ? "Get an API key" : "Request Cloud access" };

export const usd = (n: number, digits = 2) => `$${n.toLocaleString("en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits })}`;
