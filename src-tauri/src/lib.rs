mod console;
mod libvirt;

pub fn run() {
    tauri::Builder::default()
        .manage(libvirt::AppState::default())
        .invoke_handler(tauri::generate_handler![
            libvirt::connect,
            libvirt::disconnect,
            libvirt::host_info,
            libvirt::list_domains,
            libvirt::domain_action,
            libvirt::get_xml,
            libvirt::define_xml,
            console::open_console,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Apuama");
}
