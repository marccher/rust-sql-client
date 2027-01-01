fn main() {
    // Incorpora l'icona nell'eseguibile Windows (Esplora file, taskbar).
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("icon.ico")
        .compile()
        .expect("impossibile incorporare l'icona");
}
