import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { applicationsIcon, install, installer, openInstalled } from "./api";
import Installer from "./ui/Installer";

const root = ReactDOM.createRoot(document.getElementById("root") as HTMLElement);

installer().then((info) =>
  root.render(
    <React.StrictMode>
      {info === null ? (
        <App />
      ) : (
        <Installer
          replaces={info.replaces}
          loadFolderIcon={applicationsIcon}
          onInstall={install}
          onOpenInstalled={openInstalled}
        />
      )}
    </React.StrictMode>,
  ),
);
