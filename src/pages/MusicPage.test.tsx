import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
import { invoke } from "@tauri-apps/api/core";
import { MusicTab } from "./MusicPage";

afterEach(cleanup);

describe("MusicTab 导入区", () => {
  it("默认收起，切换栏展开其一，再点收回", () => {
    render(<MusicTab />);
    const localBtn = screen.getByRole("button", { name: "导入本地音频", hidden: true });
    const sourceInput = screen.getByLabelText("音源链接");
    expect(localBtn.closest(".music-import")?.hasAttribute("hidden")).toBe(true);
    expect(sourceInput.closest("div[hidden]")).not.toBeNull();

    fireEvent.click(screen.getByRole("tab", { name: /音源导入/ }));
    expect(sourceInput.closest("div[hidden]")).toBeNull();
    expect(localBtn.closest(".music-import")?.hasAttribute("hidden")).toBe(true);

    fireEvent.click(screen.getByRole("tab", { name: /本地 \/ 直链/ }));
    expect(localBtn.closest(".music-import")?.hasAttribute("hidden")).toBe(false);
    expect(sourceInput.closest("div[hidden]")).not.toBeNull();

    fireEvent.click(screen.getByRole("tab", { name: /本地 \/ 直链/ }));
    expect(localBtn.closest(".music-import")?.hasAttribute("hidden")).toBe(true);
  });

  it("音源导入报错标红（is-error + alert）", async () => {
    vi.mocked(invoke).mockRejectedValueOnce(new Error("Command music_fetch_source not allowed by ACL"));
    render(<MusicTab />);
    fireEvent.click(screen.getByRole("tab", { name: /音源导入/ }));
    fireEvent.change(screen.getByLabelText("音源链接"), { target: { value: "https://example.com/list.json" } });
    fireEvent.click(screen.getByRole("button", { name: "从链接导入" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("not allowed by ACL");
    expect(alert.className).toContain("is-error");
    await waitFor(() => expect(vi.mocked(invoke)).toHaveBeenCalledWith("music_fetch_source", { url: "https://example.com/list.json" }));
  });
});
