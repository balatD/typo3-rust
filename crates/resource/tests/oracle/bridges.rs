//! The FAL seams of other crates: the resources of the link service (`typo3-html`) and the FAL
//! hooks of the DataHandler (`typo3-datahandler`).

use std::rc::Rc;

use typo3_core::Environment;
use typo3_resource::Configuration;

use super::schema_of;

fn instance() -> (tempfile::TempDir, Environment) {
    let root = tempfile::tempdir().expect("temporary instance directory");
    std::fs::create_dir_all(root.path().join("fileadmin/sub")).expect("fileadmin");
    std::fs::write(root.path().join("fileadmin/a.txt"), "hello").expect("file");
    std::fs::write(root.path().join("fileadmin/sub/b.txt"), "world").expect("file");
    let environment = Environment {
        project_path: "/instance".into(),
        public_path: "/instance".into(),
        mounts: vec![("/instance/".into(), root.path().to_path_buf())],
        mtimes: Default::default(),
    };
    (root, environment)
}

#[cfg(feature = "html")]
pub fn link_resources() {
    use typo3_html::link_service::{Resource, Resources};
    use typo3_resource::link_service::LinkResources;

    let (connection, tca) = schema_of("FileRepository");
    let (_root, environment) = instance();
    let resources = LinkResources::new(
        Rc::new(connection),
        &tca,
        environment,
        Configuration::default(),
        1_700_000_000,
    );
    let file = |uid: i64, identifier: &str, name: &str| Resource::File {
        uid,
        identifier: identifier.as_bytes().to_vec(),
        name: name.as_bytes().to_vec(),
        fallback_storage: false,
    };
    // The first lookup creates the default storage and indexes the file
    assert_eq!(
        resources.file_by_identifier(b"1:/a.txt").expect("indexed"),
        Some(file(1, "/a.txt", "a.txt"))
    );
    assert_eq!(
        resources.file(b"1").expect("file"),
        Some(file(1, "/a.txt", "a.txt"))
    );
    assert_eq!(resources.file(b"2").expect("missing file"), None);
    assert_eq!(
        resources.file_or_folder(b"1:/sub/b.txt").expect("file"),
        Some(file(2, "/sub/b.txt", "b.txt"))
    );
    let folder = Resource::Folder {
        storage: 1,
        identifier: b"/sub/".to_vec(),
        fallback_storage: false,
    };
    assert_eq!(
        resources.folder(b"1:/sub/").expect("folder"),
        Some(folder.clone())
    );
    assert_eq!(
        resources.file_or_folder(b"1:/sub/").expect("folder"),
        Some(folder)
    );
    assert_eq!(
        resources.folder(b"1:/missing/").expect("missing folder"),
        None
    );
    assert!(
        resources
            .public_file_exists(b"fileadmin/a.txt")
            .expect("public file")
    );
    assert!(
        !resources
            .public_file_exists(b"fileadmin/sub")
            .expect("directory")
    );
}

#[cfg(feature = "datahandler")]
pub fn datahandler_storages() {
    use typo3_datahandler::{FileStorages, StoredFile};
    use typo3_resource::datahandler::DataHandlerStorages;
    use typo3_resource::user::{self, BackendUserData};
    use typo3_resource::{ApplicationType, Fal, Request, factory};

    let (connection, tca) = schema_of("FileRepository");
    let (root, environment) = instance();
    connection
        .execute_batch("INSERT INTO sys_filemounts (uid, pid, title, identifier) VALUES (1, 0, 'Sub', '1:/sub/')")
        .expect("file mount");
    {
        let fal = Fal::new(
            &connection,
            &tca,
            &environment,
            Configuration::default(),
            1_700_000_000,
        );
        factory::get_file_object_from_combined_identifier(&fal, "1:/a.txt").expect("indexed");
        factory::get_file_object_from_combined_identifier(&fal, "1:/sub/b.txt").expect("indexed");
    }
    // The storages of a backend request get the permissions of the user when they are created
    let mut fal = Fal::new(
        &connection,
        &tca,
        &environment,
        Configuration::default(),
        1_700_000_000,
    );
    fal.request = Some(Request {
        application: ApplicationType::Backend,
        entry_script_url: String::new(),
        eid: false,
    });
    let editor = BackendUserData {
        uid: 2,
        username: "editor".into(),
        file_mounts: "1".into(),
        file_permissions: "readFolder,readFile,writeFile".into(),
        ..BackendUserData::default()
    };
    fal.user = Some(user::user(&fal, &editor).expect("user"));
    let storages = DataHandlerStorages {
        fal: &fal,
        user: &editor,
    };
    assert!(
        storages
            .uses_disallowed_file_mount(1, "read")
            .expect("outside the mount")
    );
    assert!(
        !storages
            .uses_disallowed_file_mount(2, "read")
            .expect("inside the mount")
    );
    assert!(
        !storages
            .check_file_action_permission(1, "editMeta")
            .expect("outside the mount")
    );
    assert!(
        storages
            .check_file_action_permission(2, "editMeta")
            .expect("inside the mount")
    );
    assert_eq!(
        storages
            .retrieve_file_or_folder("1:/sub/b.txt")
            .expect("file"),
        Some(StoredFile {
            uid: 2,
            storage: 1,
            identifier: "/sub/b.txt".into(),
            name: "b.txt".into()
        })
    );
    assert_eq!(
        storages.retrieve_file_or_folder("1:/sub/").expect("folder"),
        None
    );
    std::fs::write(root.path().join("fileadmin/sub/b.txt"), "changed content").expect("file");
    storages.update_index_entry(2).expect("updated");
    let size = connection
        .fetch_all("SELECT size FROM sys_file WHERE uid = 2", &[])
        .expect("sys_file")[0]["size"]
        .as_int();
    assert_eq!(size, 15);
}
