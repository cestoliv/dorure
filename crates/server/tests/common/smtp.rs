//! An SMTP server that keeps each message.

use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
};

/// The recipient and the text of each message, oldest first.
pub type Mails = Arc<Mutex<Vec<(String, String)>>>;

/// Returns the URL of the server. It runs until the test process ends.
pub fn start() -> (String, Mails) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let url = format!("smtp://{}", listener.local_addr().expect("an address"));
    let mails = Mails::default();
    let kept = mails.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mails = kept.clone();
            thread::spawn(move || serve(&stream.expect("a connection"), &mails));
        }
    });
    (url, mails)
}

fn serve(stream: &TcpStream, mails: &Mails) {
    let mut lines = BufReader::new(stream)
        .lines()
        .map_while(|line| line.ok().map(|line| line + "\n"));
    // A client that left has no use for the answer.
    let answer = |text: &str| {
        let mut stream = stream;
        let _ = stream.write_all(format!("{text}\r\n").as_bytes());
    };
    let mut to = String::new();
    answer("220 test");
    while let Some(line) = lines.next() {
        if let Some(address) = line.trim().strip_prefix("RCPT TO:<") {
            to = String::from(address.trim_end_matches('>'));
        }
        if line.starts_with("DATA") {
            answer("354 go on");
            let text: String = lines.by_ref().take_while(|line| line != ".\n").collect();
            // The body is quoted-printable, which breaks long lines.
            let text = text.replace("=\n", "").replace("=3D", "=");
            mails.lock().expect("no panic").push((to.clone(), text));
        }
        answer("250 ok");
        if line.starts_with("QUIT") {
            return;
        }
    }
}
