mod clipboard;
mod clone;
mod console;
mod create;
mod devices;
mod guest;
mod hardware;
mod iso;
mod libvirt;
mod migrate;
mod networks;
mod passthrough;
mod serial;
mod snapshots;
mod spice;
mod storage;
mod usbredir;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(libvirt::AppState::default())
        .invoke_handler(tauri::generate_handler![
            libvirt::connect,
            libvirt::disconnect,
            libvirt::host_info,
            libvirt::list_domains,
            libvirt::domain_action,
            libvirt::rename_vm,
            libvirt::get_description,
            libvirt::set_description,
            libvirt::send_keys,
            libvirt::screenshot_vm,
            libvirt::delete_vm,
            libvirt::get_xml,
            libvirt::define_xml,
            migrate::migrate_vm,
            clone::clone_vm,
            clipboard::clipboard_read,
            clipboard::clipboard_write,
            console::open_console,
            serial::open_serial,
            serial::add_serial,
            usbredir::usb_list_local,
            usbredir::usb_redirect,
            usbredir::usb_stop,
            usbredir::usb_redirections,
            usbredir::usb_channels,
            usbredir::usb_add_channels,
            create::create_options,
            create::create_vm,
            iso::iso_catalog,
            iso::download_iso,
            iso::download_iso_url,
            iso::download_boot_file,
            devices::list_media,
            devices::change_media,
            guest::guest_info,
            hardware::get_hardware,
            hardware::set_resources,
            hardware::set_video,
            hardware::set_tpm,
            hardware::set_sound,
            hardware::set_disk_discard,
            hardware::set_disk_cache,
            hardware::set_firmware,
            hardware::set_balloon,
            hardware::set_max_memory,
            hardware::add_dimm,
            hardware::remove_dimm,
            hardware::set_numa,
            hardware::set_vcpu_pins,
            hardware::clear_direct_kernel,
            hardware::set_smbios,
            hardware::set_on_crash,
            hardware::set_hyperv,
            hardware::set_clock,
            hardware::set_vcpu_current,
            hardware::set_cpuset,
            hardware::add_network_disk,
            hardware::set_usb_controller,
            hardware::set_disk_io,
            hardware::set_extra,
            hardware::set_nic,
            hardware::set_boot_order,
            hardware::add_disk,
            hardware::remove_disk,
            hardware::resize_disk,
            hardware::add_nic,
            hardware::remove_nic,
            hardware::set_nic_link,
            hardware::add_share,
            hardware::remove_share,
            snapshots::list_snapshots,
            snapshots::create_snapshot,
            snapshots::revert_snapshot,
            snapshots::delete_snapshot,
            passthrough::list_host_devices,
            passthrough::list_passthrough,
            passthrough::attach_hostdev,
            passthrough::detach_hostdev,
            storage::list_pools,
            storage::pool_action,
            storage::create_pool,
            storage::list_volumes,
            storage::create_volume,
            storage::delete_volume,
            storage::clone_volume,
            storage::upload_volume,
            storage::download_volume,
            networks::list_networks,
            networks::network_action,
            networks::create_network,
            networks::set_dhcp_range,
            networks::add_dhcp_host,
            networks::remove_dhcp_host,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Apuama");
}
