use std::{collections::HashMap, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use xatu_server::persistence;

const SSL_REQUEST: i32 = 80_877_103;
const AUTHENTICATION_CLEARTEXT_PASSWORD: i32 = 3;

#[derive(Debug, PartialEq)]
struct Startup {
    tls_requested: bool,
    user: Option<String>,
    database: Option<String>,
    password: Option<String>,
}

async fn read_body(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let len = stream.read_i32().await?;
    let mut body = vec![0; len as usize - 4];
    stream.read_exact(&mut body).await?;
    Ok(body)
}

async fn accept_startup(listener: &TcpListener) -> std::io::Result<Startup> {
    let (mut stream, _) = listener.accept().await?;
    let mut tls_requested = false;
    let params = loop {
        let body = read_body(&mut stream).await?;
        if body[..4] == SSL_REQUEST.to_be_bytes() {
            tls_requested = true;
            stream.write_all(b"N").await?;
            continue;
        }
        break body[4..]
            .split(|b| *b == 0)
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect::<Vec<_>>();
    };
    let params: HashMap<_, _> = params
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[key, value]| (key.clone(), value.clone()))
        .collect();

    stream.write_u8(b'R').await?;
    stream.write_i32(8).await?;
    stream.write_i32(AUTHENTICATION_CLEARTEXT_PASSWORD).await?;
    let password = match stream.read_u8().await {
        Ok(b'p') => {
            let body = read_body(&mut stream).await?;
            Some(String::from_utf8_lossy(body.strip_suffix(&[0]).unwrap_or(&body)).into_owned())
        }
        _ => None,
    };
    if password.is_some() {
        let error = b"SFATAL\0C28P01\0Mfake server\0\0";
        stream.write_u8(b'E').await?;
        stream.write_i32(4 + error.len() as i32).await?;
        stream.write_all(error).await?;
    }
    Ok(Startup {
        tls_requested,
        user: params.get("user").cloned(),
        database: params.get("database").cloned(),
        password,
    })
}

async fn connect(listener: &TcpListener, connection_string: &str) -> anyhow::Result<Startup> {
    let client = persistence::Client::new(&persistence::Config {
        enabled: true,
        connection_string: connection_string.into(),
        driver_name: "postgres".into(),
        ..persistence::Config::default()
    })?;
    let (startup, query) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(10), accept_startup(listener)),
        client.checkout_stalled_node_records(true, 1)
    );
    let Ok(startup) = startup else {
        anyhow::bail!("the client never connected: {:?}", query.err());
    };
    Ok(startup?)
}

#[test]
#[expect(
    unsafe_code,
    reason = "set_var is unsafe because another thread may read the environment; this binary's only test sets it before starting its runtime"
)]
fn settings_missing_from_the_connection_string_come_from_the_libpq_environment() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let port = listener.local_addr().unwrap().port();
    for (name, value) in [
        ("PGHOST", "127.0.0.1".to_string()),
        ("PGPORT", port.to_string()),
        ("PGUSER", "env-user".into()),
        ("PGDATABASE", "env-db".into()),
        ("PGPASSWORD", "env-password".into()),
        ("PGSSLMODE", "disable".into()),
    ] {
        unsafe { std::env::set_var(name, value) };
    }

    runtime.block_on(async {
        assert_eq!(
            connect(
                &listener,
                &format!("postgres://xatu@127.0.0.1:{port}/xatu?sslmode=disable")
            )
            .await
            .unwrap(),
            Startup {
                tls_requested: false,
                user: Some("xatu".into()),
                database: Some("xatu".into()),
                password: Some("env-password".into()),
            }
        );
        assert_eq!(
            connect(&listener, "postgres://").await.unwrap(),
            Startup {
                tls_requested: false,
                user: Some("env-user".into()),
                database: Some("env-db".into()),
                password: Some("env-password".into()),
            }
        );
        assert_eq!(
            connect(
                &listener,
                &format!("postgres://url-user:url-password@127.0.0.1:{port}/url-db")
            )
            .await
            .unwrap(),
            Startup {
                tls_requested: false,
                user: Some("url-user".into()),
                database: Some("url-db".into()),
                password: Some("url-password".into()),
            }
        );
    });
}
