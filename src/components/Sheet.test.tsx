import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { getNavSnapshot, initRouter, navigate, resetRouterForTests } from "../lib/router";
import { Sheet } from "./Sheet";

function boot(path = "/"): void {
  resetRouterForTests();
  window.history.replaceState(null, "", path);
  initRouter();
}

function Harness({ closeDisabled = false }: { closeDisabled?: boolean }) {
  const [open, setOpen] = useState(true);
  return open ? (
    <Sheet title={<>测试抽屉</>} testId="test-sheet" closeDisabled={closeDisabled} onClose={() => setOpen(false)}>
      <button type="button" onClick={() => setOpen(false)}>
        关闭
      </button>
    </Sheet>
  ) : (
    <p>已关闭</p>
  );
}

describe("Sheet 关闭路径（审计修复 B 组）", () => {
  it("二级页抽屉开着按系统返回：只关抽屉不退页，再返回才退页", async () => {
    boot("/");
    navigate("/me");
    navigate("/settings");
    render(<Harness />);
    expect(screen.getByTestId("test-sheet")).toBeInTheDocument();

    window.history.back();
    await waitFor(() => expect(screen.getByText("已关闭")).toBeInTheDocument());
    const route = getNavSnapshot().route;
    expect(route.kind === "secondary" ? route.pageId : null).toBe("P14");
    expect(window.location.pathname).toBe("/settings");

    window.history.back();
    await waitFor(() => expect(getNavSnapshot().route).toEqual({ kind: "tab", tab: "me" }));
  });

  it("Tab 层抽屉自压历史条目：系统返回关抽屉不退出，UI 关闭消费条目", async () => {
    boot("/");
    render(<Harness />);
    window.history.back();
    await waitFor(() => expect(screen.getByText("已关闭")).toBeInTheDocument());
    expect(getNavSnapshot().route).toEqual({ kind: "tab", tab: "messages" });
    expect(window.location.pathname).toBe("/messages");
  });

  it("closeDisabled（异步中）：Esc 与遮罩都不关", () => {
    boot("/");
    render(<Harness closeDisabled />);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.getByTestId("test-sheet")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("test-sheet"));
    expect(screen.getByTestId("test-sheet")).toBeInTheDocument();
  });

  it("抓手/标题区下拉关闭：小拖回弹、大拖收回", async () => {
    boot("/");
    render(<Harness />);
    // jsdom 无 PointerEvent/clientY：用 MouseEvent 派发同名事件（React 同样接收）
    const ptr = (el: Element, type: string, clientY: number) =>
      fireEvent(el, new MouseEvent(type, { bubbles: true, clientY }));
    const grab = screen.getByTestId("test-sheet-grab");
    // 小拖 30px 松手回弹不关
    ptr(grab, "pointerdown", 100);
    ptr(grab, "pointermove", 130);
    ptr(grab, "pointerup", 130);
    expect(screen.getByTestId("test-sheet")).toBeInTheDocument();
    // 标题区下拉 90px 松手关闭（长面板遮罩可点区小时的主要收回手势）
    const head = screen.getByText("测试抽屉").closest(".sheet__head")!;
    ptr(head, "pointerdown", 100);
    ptr(head, "pointermove", 190);
    ptr(head, "pointerup", 190);
    await waitFor(() => expect(screen.getByText("已关闭")).toBeInTheDocument());
  });

  it("嵌套抽屉 Esc 只关最上层", async () => {
    boot("/");
    function Nested() {
      const [outer, setOuter] = useState(true);
      const [inner, setInner] = useState(true);
      return (
        <>
          {outer ? (
            <Sheet title={<>外层</>} testId="outer-sheet" onClose={() => setOuter(false)}>
              <span>外层内容</span>
            </Sheet>
          ) : null}
          {inner ? (
            <Sheet title={<>内层</>} testId="inner-sheet" onClose={() => setInner(false)}>
              <span>内层内容</span>
            </Sheet>
          ) : null}
        </>
      );
    }
    render(<Nested />);
    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("inner-sheet")).not.toBeInTheDocument());
    expect(screen.getByTestId("outer-sheet")).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("outer-sheet")).not.toBeInTheDocument());
  });
});
