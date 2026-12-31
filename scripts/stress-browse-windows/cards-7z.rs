// secret.7z, whose names are encrypted too, from the photos in a folder. Password: blaze
use sevenz_rust2::{encoder_options::AesEncoderOptions, ArchiveEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod, Password};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut w = ArchiveWriter::create(&a[1]).unwrap();
    w.set_content_methods(vec![AesEncoderOptions::new(Password::from("blaze")).into(), EncoderConfiguration::new(EncoderMethod::LZMA2)]);
    w.set_encrypt_header(true);
    for f in std::fs::read_dir(&a[2]).unwrap().flatten().filter(|f| f.path().is_file()) {
        let n = format!("Secret folder/{}", f.file_name().to_string_lossy());
        w.push_archive_entry(ArchiveEntry::from_path(f.path(), n), Some(std::fs::File::open(f.path()).unwrap())).unwrap();
    }
    w.finish().unwrap();
}
