import { $, invoke } from "./ipc.js";

export function wireWirelessEvents() {
    $("btn-wifi-usb-handoff").onclick = async () => {
      const st = $("wifi-adb-status");
      st.textContent = "Switching USB phone to wireless ADB...";
      try {
        st.textContent = await invoke("wireless_adb_enable_usb_wifi");
      } catch (err) {
        st.textContent = String(err || "Wireless handoff failed.");
      }
    };
    $("btn-wifi-pair").onclick = async () => {
      const st = $("wifi-adb-status");
      try {
        st.textContent = await invoke("wireless_adb_pair", {
          hostPort: $("input-wifi-addr").value || "",
          code: $("input-wifi-code").value || "",
        });
        $("input-wifi-code").value = "";
      } catch (err) {
        st.textContent = String(err || "Pairing failed.");
      }
    };
    $("btn-wifi-connect").onclick = async () => {
      const st = $("wifi-adb-status");
      try {
        st.textContent = await invoke("wireless_adb_connect", {
          hostPort: $("input-wifi-addr").value || "",
        });
      } catch (err) {
        st.textContent = String(err || "Wireless connect failed.");
      }
    };
    if ($("btn-wifi-disconnect")) {
      $("btn-wifi-disconnect").onclick = async () => {
        const st = $("wifi-adb-status");
        try {
          st.textContent = await invoke("wireless_adb_disconnect", {
            hostPort: $("input-wifi-addr").value || "",
          });
        } catch (err) {
          st.textContent = String(err || "Wireless disconnect failed.");
        }
      };
    }
}
