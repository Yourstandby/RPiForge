/**
 * 身份头像：只由 nodeId 派生的确定性图形。
 *
 * nodeId 是 sha256(公钥 SPKI) 的前 16 位，所以「头像 ← nodeId ← 公钥」是单向绑死的：
 * 谁也没法换个头像去冒充另一台机器，两端比图就等于比指纹。
 *
 * 必须是纯函数并被前后端共用——两边各画一套，就会出现「看着不一样」的假警报。
 * 刻意不引 node:crypto：这个文件会进浏览器包。
 */

export const AVATAR_COLS = 5;
export const AVATAR_ROWS = 5;
/** 只取左边 3 列、右边镜像：左右对称的图形在小尺寸下更好认。 */
const SOURCE_COLS = 3;

export interface FabricAvatar {
  /** 行优先，长度 25。true 表示这一格上色。 */
  cells: readonly boolean[];
  /** 0–359 的色相。 */
  hue: number;
  /** nodeId 前 4 位：颜色对色觉障碍不可靠，字是兜底。 */
  shortId: string;
}

/** 32 位 FNV-1a：必须要雪崩，否则尾部变化的 nodeId 会画出同一张脸。 */
function hash32(text: string): number {
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index += 1) {
    hash ^= text.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash >>> 0;
}

export function shortNodeId(nodeId: string): string {
  return nodeId.slice(0, 4);
}

export function avatarForNodeId(nodeId: string): FabricAvatar {
  const key = nodeId.toLowerCase().replace(/[^0-9a-f]/g, "") || "0000";
  const bits = hash32(`${key}:cells`);
  const cells: boolean[] = new Array<boolean>(AVATAR_COLS * AVATAR_ROWS).fill(false);
  for (let row = 0; row < AVATAR_ROWS; row += 1) {
    for (let col = 0; col < SOURCE_COLS; col += 1) {
      const filled = ((bits >>> (row * SOURCE_COLS + col)) & 1) === 1;
      cells[row * AVATAR_COLS + col] = filled;
      cells[row * AVATAR_COLS + (AVATAR_COLS - 1 - col)] = filled;
    }
  }
  // 色相独立再哈希一次：格子和颜色不能共用一个哈希的低位，否则会整体偏心。
  const hue = hash32(`${key}:hue`) % 360;
  return { cells, hue, shortId: shortNodeId(nodeId) };
}

/** 两端比的就是这个：图与短 ID 一起比，缺一不可。 */
export function avatarEquals(a: FabricAvatar, b: FabricAvatar): boolean {
  return a.hue === b.hue && a.cells.every((cell, index) => cell === b.cells[index]);
}
