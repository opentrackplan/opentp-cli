// Load generator for a dedicated, local, disposable broker. This does not
// ship with the CLI. Each run appends to silver.perf and prints only counts.
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.charset.StandardCharsets;
import java.util.Properties;
import java.util.concurrent.atomic.*;
import java.util.concurrent.locks.LockSupport;
import org.apache.kafka.clients.producer.*;
import org.apache.kafka.common.serialization.ByteArraySerializer;

public final class Traffic {
    public static void main(String[] args) throws Exception {
        if (args.length < 4 || !args[0].matches("127\\.0\\.0\\.1:[0-9]+"))
            throw new IllegalArgumentException("Expected 127.0.0.1:PORT cycle.jsonl PARTITIONS SECONDS@RATE ...");
        byte[][] data = Files.readAllLines(Path.of(args[1])).stream()
            .map(s -> s.getBytes(StandardCharsets.UTF_8)).toArray(byte[][]::new);
        if (data.length != 10_000 || data[0].length != 2048) throw new IllegalArgumentException("Unexpected cycle");
        int partitions = Integer.parseInt(args[2]);
        Properties config = new Properties();
        config.setProperty("bootstrap.servers", args[0]);
        config.setProperty("client.id", "opentp-bench-producer");
        config.setProperty("linger.ms", "20");
        config.setProperty("batch.size", System.getenv().getOrDefault("OPENTP_TEST_BATCH_BYTES", "196608"));
        config.setProperty("buffer.memory", "67108864");
        config.setProperty("compression.type", System.getenv().getOrDefault("OPENTP_TEST_CODEC", "zstd"));
        try (var admin = org.apache.kafka.clients.admin.Admin.create(config)) {
            var topic = admin.describeTopics(java.util.List.of("silver.perf"))
                .allTopicNames().get().get("silver.perf");
            if (partitions < 1 || topic.partitions().size() < partitions)
                throw new IllegalArgumentException("Create a dedicated topic with sufficient partitions");
        }
        config.setProperty("acks", "all");
        config.setProperty("enable.idempotence", "true");
        config.setProperty("max.block.ms", "15000");
        config.setProperty("delivery.timeout.ms", "30000");
        config.setProperty("request.timeout.ms", "10000");
        try (var producer = new KafkaProducer<byte[], byte[]>(config, new ByteArraySerializer(), new ByteArraySerializer())) {
            AtomicLong ack = new AtomicLong();
            AtomicReference<Exception> error = new AtomicReference<>();
            Callback callback = (meta, exception) -> {
                if (exception != null) error.compareAndSet(null, exception);
                else ack.incrementAndGet();
            };
            long n = 0;
            for (int step = 3; step < args.length; step++) {
                String[] phase = args[step].split("@");
                int rate = Integer.parseInt(phase[1]);
                long total = (long) rate * Integer.parseInt(phase[0]);
                long start = System.nanoTime();
                System.out.printf("start %d %d %d %d%n", System.currentTimeMillis(), rate, n, ack.get());
                for (long i = 0; i < total; i++, n++) {
                    if (i % 32 == 0) {
                        if (error.get() != null) throw error.get();
                        long until = start + i * 1_000_000_000L / rate;
                        long delay = until - System.nanoTime();
                        if (delay > 0) LockSupport.parkNanos(delay);
                    }
                    byte[] frame = data[(int) (n % data.length)];
                    // Kafka serializes and copies these bytes during send().
                    long id = n;
                    for (int index = 19; index >= 8; index--) {
                        frame[index] = (byte) ('0' + id % 10);
                        id /= 10;
                    }
                    producer.send(new ProducerRecord<byte[], byte[]>("silver.perf",
                        (int) (n % partitions), null, frame), callback);
                    if ((i + 1) % rate == 0)
                        System.out.printf("tick %d %d %d %d%n", System.currentTimeMillis(), rate, n + 1, ack.get());
                }
                producer.flush();
                if (error.get() != null) throw error.get();
                if (ack.get() != n) throw new IllegalStateException("Missing delivery acknowledgement");
                System.out.printf("end %d %d %d %d%n", System.currentTimeMillis(), rate, n, ack.get());
            }
        }
    }
}
