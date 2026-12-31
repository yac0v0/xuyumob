// P08 → P07 的预填草稿暂存（模板创建 / 导入预览确认后进入编辑页）。
import type { FriendInput } from "./api";

/** P08 创建时选定的模型绑定（布局屏2）：随草稿带到 P07，保存落库后
 * 立即 friend_bind_model；不选（null）= 创建后再绑，不设全局默认模型。 */
export interface PendingBinding {
  providerId: string;
  model: string;
  contextWindow: number | null;
}

let pending: FriendInput | null = null;
let pendingBinding: PendingBinding | null = null;

export function setPendingDraft(draft: FriendInput | null, binding?: PendingBinding | null): void {
  pending = draft;
  pendingBinding = binding ?? null;
}

export function takePendingDraft(): FriendInput | null {
  const d = pending;
  pending = null;
  return d;
}

export function takePendingBinding(): PendingBinding | null {
  const b = pendingBinding;
  pendingBinding = null;
  return b;
}
