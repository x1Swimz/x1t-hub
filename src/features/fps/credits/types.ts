export interface CreditTransaction {
  timestamp: string;
  kind: "spend" | "refund" | "redeem" | string;
  amount: number;
  note: string;
}

export interface CreditStatus {
  daily_remaining: number;
  daily_allowance: number;
  purchased_credits: number;
  last_reset_date: string;
  reset_at: string;
  seconds_until_reset: number;
  integrity_ok: boolean;
  transactions: CreditTransaction[];
}

export interface CreditPackage {
  id: string;
  name: string;
  credits: number;
  price_thb: number;
}
