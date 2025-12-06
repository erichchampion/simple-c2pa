use crate::certificates::Certificate;
use crate::common::{FileData, SimpleC2PAError};
use c2pa::{create_signer, Ingredient, Manifest, SigningAlg};
use log::debug;
use mime_guess;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::path::Path;
use std::result::Result;
use std::sync::{Arc, Mutex};
use std::vec;

const APPLICATION_NAME: &str = "Simple-C2PA";
const APPLICATION_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, uniffi::Object)]
pub struct ApplicationInfo {
    pub name: String,
    pub version: String,
    pub icon_uri: Option<String>,
}

#[uniffi::export]
impl ApplicationInfo {
    #[uniffi::constructor]
    pub fn new(name: String, version: String, icon_uri: Option<String>) -> Arc<Self> {
        Arc::new(ApplicationInfo {
            name,
            version,
            icon_uri,
        })
    }
}

impl Display for ApplicationInfo {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        write!(f, "{}/{}", self.name, self.version)
    }
}

#[derive(Debug, uniffi::Object)]
pub struct ContentCredentials {
    certificate: Arc<Certificate>,
    file: Arc<FileData>,
    application_info: Arc<ApplicationInfo>,
    pub(crate) manifest: Mutex<Manifest>,
}

#[uniffi::export]
impl ContentCredentials {
    #[uniffi::constructor]
    pub fn new(
        certificate: Arc<Certificate>,
        file: Arc<FileData>,
        application_info: Option<Arc<ApplicationInfo>>,
    ) -> Arc<Self> {
        let app_info = application_info.unwrap_or(ApplicationInfo::new(
            APPLICATION_NAME.to_owned(),
            APPLICATION_VERSION.to_owned(),
            None,
        ));
        let path = file.get_path().unwrap();
        let mut ingredient = Ingredient::from_file(path).unwrap();
        let mime_path = file.get_path().unwrap();
        let mime_type = mime_guess::from_path(&mime_path).first_or_octet_stream();

        if mime_type.type_() == "image" {
            ingredient
                .set_thumbnail(mime_type.essence_str(), file.get_bytes().unwrap())
                .unwrap();
        }

        let claim_generator = app_info.to_string();
        let mut manifest = Manifest::new(claim_generator);
        manifest.set_parent(ingredient).unwrap();

        Arc::new(ContentCredentials {
            certificate,
            file,
            application_info: app_info,
            manifest: Mutex::new(manifest),
        })
    }

    fn sign_manifest_with_certificate(
        &self,
        certificate: Arc<Certificate>,
        output_file: Arc<FileData>,
    ) -> Result<(), SimpleC2PAError> {
        let cert = certificate.get_certificate_bytes()?;
        let pkey = certificate.get_private_key_bytes()?;
        let algorithms = vec![
            SigningAlg::Es256,
            SigningAlg::Es384,
            SigningAlg::Es512,
            SigningAlg::Ps256,
            SigningAlg::Ps384,
            SigningAlg::Ps512,
            SigningAlg::Ed25519,
        ];
        for alg in algorithms {
            debug!("Trying algorithm {:?}... ", alg);
            let signer = create_signer::from_keys(
                &cert,
                &pkey,
                alg,
                Some("http://timestamp.digicert.com".to_string()),
            );
            match signer {
                Ok(signer) => {
                    let mut manifest = self.manifest.lock().unwrap();
                    match manifest.embed(
                        &self.file.get_path()?,
                        &output_file.get_path()?,
                        signer.as_ref(),
                    ) {
                        Ok(_) => {
                            println!("Using provided certificate and private key");
                            break;
                        }
                        Err(err) => {
                            debug!("failed: {}\n", err);
                            continue;
                        }
                    }
                }
                Err(err) => {
                    println!("failed: {}\n", err);
                    continue;
                }
            };
        }
        Ok(())
    }

    fn sign_manifest(
        &self,
        embed: bool,
        output_path: Option<String>,
    ) -> Result<Arc<FileData>, SimpleC2PAError> {
        let output_file = FileData::new(output_path.clone(), None, None);
        if !embed {
            let mut manifest = self.manifest.lock().unwrap();
            manifest.set_sidecar_manifest();
        }

        self.sign_manifest_with_certificate(self.certificate.clone(), output_file.clone())?;
        Ok(output_file)
    }

    pub fn embed_manifest(
        &self,
        output_path: Option<String>,
    ) -> Result<Arc<FileData>, SimpleC2PAError> {
        self.sign_manifest(true, output_path)
    }

    pub fn export_manifest(
        &self,
        media_path: Option<String>,
        manifest_path: Option<String>,
    ) -> Result<Arc<FileData>, SimpleC2PAError> {
        let result = self.sign_manifest(false, media_path.clone());

        if let Some(med_path) = media_path {
            if let Some(man_path) = manifest_path {
                let full_path = Path::new(med_path.as_str());
                let directory = full_path.parent().unwrap();
                let file_name_without_ext = full_path.file_stem().unwrap();
                let file_name_with_c2pa =
                    format!("{}.c2pa", file_name_without_ext.to_string_lossy());
                let default_path = directory.join(&file_name_with_c2pa);
                if default_path != Path::new(&man_path) {
                    std::fs::rename(&default_path, &man_path)?;
                }
            }
        }

        result
    }
}
