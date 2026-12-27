//! 本地 CA：首次运行生成并持久化，之后复用；文件名与旧原型一致，
//! 便于复用用户已安装过的根证书。

use hudsucker::rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct CaFiles {
    pub cert_pem: PathBuf,
    pub cert_der: PathBuf,
    pub key_pem: PathBuf,
}

pub fn ca_files() -> CaFiles {
    let dir = crate::config_dir();
    CaFiles {
        cert_pem: dir.join("proxy-ca.pem"),
        cert_der: dir.join("proxy-ca.cer"),
        key_pem: dir.join("proxy-ca-key.pem"),
    }
}

pub struct LoadedCa {
    pub cert_pem: String,
    pub key_pem: String,
    pub generated: bool,
}

fn try_load(files: &CaFiles) -> Option<(String, String)> {
    let cert_pem = std::fs::read_to_string(&files.cert_pem).ok()?;
    let key_pem = std::fs::read_to_string(&files.key_pem).ok()?;
    let key = KeyPair::from_pem(&key_pem).ok()?;
    Issuer::from_ca_cert_pem(&cert_pem, key).ok()?;
    Some((cert_pem, key_pem))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("写入 {} 失败: {}", tmp.display(), e))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("重命名 {} 失败: {}", path.display(), e))
}

/// 加载已有 CA；不存在或损坏则生成新的自签 CA 并落盘。
pub fn load_or_generate() -> Result<LoadedCa, String> {
    let files = ca_files();
    if let Some((cert_pem, key_pem)) = try_load(&files) {
        return Ok(LoadedCa { cert_pem, key_pem, generated: false });
    }

    let dir = crate::config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建 {} 失败: {}", dir.display(), e))?;

    let key = KeyPair::generate().map_err(|e| format!("生成 CA 私钥失败: {e}"))?;
    let mut params = CertificateParams::default();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "Token Record Local Proxy CA");
    dn.push(DnType::OrganizationName, "Token Record");
    params.distinguished_name = dn;
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    let cert = params
        .self_signed(&key)
        .map_err(|e| format!("签发 CA 证书失败: {e}"))?;
    let cert_pem = cert.pem();
    let key_pem = key.serialize_pem();
    let cert_der = cert.der().to_vec();

    write_atomic(&files.key_pem, key_pem.as_bytes())?;
    write_atomic(&files.cert_pem, cert_pem.as_bytes())?;
    write_atomic(&files.cert_der, &cert_der)?;

    Ok(LoadedCa { cert_pem, key_pem, generated: true })
}
