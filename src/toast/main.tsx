import React from "react";
import ReactDOM from "react-dom/client";
import ToastApp from "./ToastApp";
import "../styles.css";

ReactDOM.createRoot(document.getElementById("toast-root")!).render(
  <React.StrictMode>
    <ToastApp />
  </React.StrictMode>
);
