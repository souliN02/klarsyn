import { useEffect } from "react";
import { TitleBar } from "./components/TitleBar";
import { showWindow } from "./lib/api";

export function App() {
  // The window starts hidden, so nobody sees it before React has drawn it
  useEffect(() => {
    showWindow();
  }, []);

  return (
    <div className="flex h-full flex-col bg-body-tint">
      <TitleBar />
      <main className="mx-2 mb-2 flex-1 rounded-2xl bg-sheet" />
    </div>
  );
}
