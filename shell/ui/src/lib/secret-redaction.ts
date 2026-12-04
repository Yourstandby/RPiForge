/**
 * 密钥脱敏：把已知的密钥值从文本/结构里抹掉，只留可辨认的前缀。
 *
 * 用在**出口**（导出的 transcript、打包的 session bundle、报告），不是入口：
 * 我们阻止不了 agent 在它的上下文里看到真值，但能保证写出去的东西不带真值。
 *
 * 为什么按环境变量收集：桌面 App 的密钥本来就从环境/设置进来，按名字模式收集比
 * 让每个调用点自己记得传更可靠（漏传一次就等于没有）。
 */

export interface SecretFinding {
  /** 来源名（环境变量名），用于报告；不会写进脱敏文本。 */
  name: string;
  value: string;
}

/** 名字像密钥的环境变量：`OPENAI_API_KEY` / `GH_TOKEN` / `DB_PASSWORD` / `NOTION_CREDENTIAL` … */
export const SECRET_ENV_NAME = /(API_?KEY|TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIAL)/i;

/** 太短的值不脱敏：`1`、`true` 这类换掉只会把正常文本打烂。 */
export const MIN_SECRET_LENGTH = 8;

export function collectSecrets(
  env: Record<string, string | undefined>,
  options: { minLength?: number } = {},
): SecretFinding[] {
  const minLength = options.minLength ?? MIN_SECRET_LENGTH;
  const found: SecretFinding[] = [];
  for (const [name, value] of Object.entries(env)) {
    if (!value) continue;
    if (!SECRET_ENV_NAME.test(name)) continue;
    if (value.length < minLength) continue;
    found.push({ name, value });
  }
  // 长的先替换：一个密钥是另一个的前缀时，先换短的会留下残片。
  return found.sort((a, b) => b.value.length - a.value.length);
}

/** `sk-abcdef123456` → `sk-…56`；短值整体星号化，避免泄露长度和结尾。 */
export function maskSecret(value: string): string {
  if (value.length < MIN_SECRET_LENGTH) return "***";
  return `${value.slice(0, 3)}…${value.slice(-2)}`;
}

export function redactText(text: string, secrets: SecretFinding[]): string {
  if (!text || secrets.length === 0) return text;
  let out = text;
  for (const secret of secrets) {
    if (!secret.value) continue;
    out = out.split(secret.value).join(maskSecret(secret.value));
  }
  return out;
}

export function redactDeep<T>(value: T, secrets: SecretFinding[]): T {
  if (secrets.length === 0) return value;
  if (typeof value === "string") return redactText(value, secrets) as unknown as T;
  if (Array.isArray(value)) return value.map((item) => redactDeep(item, secrets)) as unknown as T;
  if (value && typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const [key, item] of Object.entries(value as Record<string, unknown>)) {
    out[key] = redactDeep(item, secrets);
    }
    return out as unknown as T;
  }
  return value;
}

/** 给报告用：只列名字和掩码，绝不返回值。 */
export function describeSecrets(secrets: SecretFinding[]): string[] {
  return secrets.map((secret) => `${secret.name} = ${maskSecret(secret.value)}`);
}
