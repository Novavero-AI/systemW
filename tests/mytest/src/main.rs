//! mytest --port N: answers "hello from mytest" on 127.0.0.1:N until Ctrl-Break.
//!
//! MYTEST_DELAY_MS   waits so long before it listens
//! MYTEST_ONCE       writes a line, and ends with this exit code
use std::io::Write;
use std::net::TcpListener;

#[link(name = "kernel32")]
extern "system" {
    fn SetConsoleCtrlHandler(handler: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
}

extern "system" fn on_control(event: u32) -> i32 {
    println!("got console event {event}, stopping");
    let _ = std::io::stdout().flush();
    std::process::exit(0)
}

fn main() {
    if let Ok(code) = std::env::var("MYTEST_ONCE") {
        println!("did the work");
        std::process::exit(code.parse().expect("an exit code"));
    }
    let args: Vec<String> = std::env::args().collect();
    let port = match args.get(1..) {
        Some([flag, port]) if flag == "--port" => port.parse::<u16>().expect("a port"),
        _ => panic!("usage: mytest --port N"),
    };
    unsafe { SetConsoleCtrlHandler(Some(on_control), 1) };
    if let Ok(ms) = std::env::var("MYTEST_DELAY_MS") {
        std::thread::sleep(std::time::Duration::from_millis(ms.parse().expect("milliseconds")));
    }
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("the port to be free");
    let state = std::env::var("STATE_DIRECTORY").unwrap_or_default();
    println!("listening on port {port} as {}, state in {state}", std::env::var("USERNAME").unwrap_or_default());
    std::fs::write(format!("{state}\\started"), "yes").expect("the state directory to be writable");
    eprintln!("a line on stderr");
    for client in listener.incoming().flatten() {
        let mut client = client;
        let _ = client.write_all(b"hello from mytest\n");
    }
}
