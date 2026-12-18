// Drives one disposable loopback broker. Only the test fixture writes to it.
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;
import org.apache.kafka.clients.admin.*;
import org.apache.kafka.clients.consumer.OffsetAndMetadata;
import org.apache.kafka.clients.producer.*;
import org.apache.kafka.common.TopicPartition;
import org.apache.kafka.common.acl.*;
import org.apache.kafka.common.resource.*;
import org.apache.kafka.common.serialization.ByteArraySerializer;

public final class KafkaFixture {
    static final String TOPIC = "silver.events", TX = "silver.transactions",
        TIME = "silver.time", BAD = "silver.bytes", LIVE = "silver.tail", CRASH = "silver.recovery",
        GROUP = "unrelated-application", PACKED = "silver.compressed";
    static final TopicPartition FIRST = new TopicPartition(TOPIC, 0);
    static final byte[] MARKER = "SYNTHETIC_KAFKA_HEADER".getBytes(StandardCharsets.UTF_8);
    static Properties config = new Properties();
    static byte[][] values;

    static AclBinding permit(String topic, AclOperation operation) {
        return new AclBinding(
            new ResourcePattern(ResourceType.TOPIC, topic, PatternType.LITERAL),
            new AccessControlEntry("User:tester", "*", operation, AclPermissionType.ALLOW));
    }

    static KafkaProducer<byte[], byte[]> producer(boolean transaction, String codec) {
        var settings = new Properties();
        settings.putAll(config);
        if (transaction) settings.put("transactional.id", "opentp-transaction-test");
        settings.put("compression.type", codec);
        settings.put("batch.size", "65536");
        settings.put("max.request.size", "2500000");
        settings.put("linger.ms", "5");
        return new KafkaProducer<>(settings, new ByteArraySerializer(), new ByteArraySerializer());
    }
    // A highly repetitive partition can pack many MiB into a small wire
    // batch. Flush one batch per partition, below and above the reader cap.
    static void compressedBatches() {
        var settings = new Properties();
        settings.putAll(config);
        settings.put("compression.type", "zstd");
        settings.put("batch.size", Integer.toString(48 << 20));
        settings.put("buffer.memory", Long.toString(64L << 20));
        settings.put("max.request.size", Integer.toString(52 << 20));
        settings.put("linger.ms", "30000");
        try (var writer = new KafkaProducer<>(settings, new ByteArraySerializer(), new ByteArraySerializer())) {
            byte[] hit = Arrays.copyOf(values[0], 128 * 1024);
            Arrays.fill(hit, values[0].length, hit.length, (byte)' ');
            for (int id = 0; id < 2; id++) {
                long t = System.currentTimeMillis();
                for (int i = 0; i < (id == 0 ? 160 : 288); i++)
                    send(writer, PACKED, id, t, hit);
                writer.flush();
            }
        }
    }

    static void send(KafkaProducer<byte[],byte[]> producer,String topic,int id,long ts,byte[] value) {
        var msg=new ProducerRecord<byte[],byte[]>(topic,id,ts,MARKER,value);
        msg.headers().add("marker",MARKER);
        producer.send(msg,(metadata,error)->{
            if(error!=null) {
                error.printStackTrace();
                Runtime.getRuntime().halt(1);
            }
        });
    }
    static void say(String text) {
        System.out.println("FIXTURE " + text);
        System.out.flush();
    }
    public static void main(String[] args) throws Exception {
        if (!args[0].matches("127\\.0\\.0\\.1:[0-9]+")) throw new IllegalArgumentException("Expected loopback");
        values=Files.readAllLines(Path.of(args[1])).stream().map(s->s.getBytes(StandardCharsets.UTF_8)).toArray(byte[][]::new);
        config.put("bootstrap.servers",args[0]);
        config.put("client.id","opentp-test-writer");
        config.put("default.api.timeout.ms","45000");
        try (Admin admin=Admin.create(config); var input=new BufferedReader(new InputStreamReader(System.in))) {
            var topics=List.of(new NewTopic(TOPIC,4,(short)1),new NewTopic(TX,1,(short)1),
                new NewTopic(TIME,2,(short)1),new NewTopic(LIVE,2,(short)1),
                new NewTopic(PACKED,2,(short)1),new NewTopic(CRASH,4,(short)1),new NewTopic(BAD,1,(short)1).configs(Map.of("max.message.bytes","2500000")));
            admin.createTopics(topics).all().get();
            // The same SCRAM principal can read events and see the metadata
            // of silver.bytes. Fetching bytes is deliberately unauthorized.
            admin.createAcls(List.of(
                permit(TOPIC, AclOperation.READ),
                permit(TOPIC, AclOperation.DESCRIBE),
                permit(BAD, AclOperation.DESCRIBE)
            )).all().get();
            try(var p=producer(false, "zstd"); var tx=producer(true, "lz4")) {
                long t=System.currentTimeMillis()-10000;
                // Exercise several compressed batches and keep partition three empty.
                String[] codecs = {"none", "gzip", "snappy"};
                for (int id = 0; id < codecs.length; id++) {
                    try (var writer = producer(false, codecs[id])) {
                        for (int i = id; i < values.length; i += 3)
                            send(writer, TOPIC, id, t, values[i]);
                    }
                }
                send(p,TIME,0,t,values[0]);
                send(p,TIME,0,t-86400000L,values[1]);
                send(p,TIME,0,t+1800000L,values[2]);
                send(p,TIME,0,t,values[4]);
                send(p,TIME,1,t-86400000L,values[1]);
                send(p,BAD,0,t,null);
                send(p,BAD,0,t,new byte[0]);
                send(p,BAD,0,t,new byte[]{-1});
                send(p,BAD,0,t,new byte[1048577]);
                send(p,BAD,0,t,values[0]);
                // A finite scan must finish across an aborted transaction
                // without counting its offsets, even at the tail.
                tx.initTransactions();
                tx.beginTransaction();
                send(tx,TX,0,t,values[0]);
                tx.commitTransaction();
                tx.beginTransaction();
                send(tx,TX,0,t,values[12]);
                tx.flush();
                tx.abortTransaction();
                tx.beginTransaction();
                send(tx,TX,0,t,values[1]);
                tx.flush();
                send(p,TX,0,t,values[4]);
                for(int i=0;i<16000;i++) send(p,CRASH,i%4,t,values[i%16]);
                p.flush();
                admin.alterConsumerGroupOffsets(GROUP,Map.of(FIRST,new OffsetAndMetadata(2))).all().get();
                say("ready");
                String command;
                while((command=input.readLine())!=null) {
                    switch(command) {
                        case "abort" -> {
                            tx.abortTransaction();
                            tx.beginTransaction();
                            send(tx,TX,0,t,values[2]);
                            tx.flush();
                            tx.abortTransaction();
                        }
                        case "append" -> {
                            for(int i=0;i<values.length;i++) send(p,LIVE,i%2,System.currentTimeMillis(),values[i]);
                            p.flush();
                        }
                        case "compressed" -> compressedBatches();
                        case "revoke" -> admin.deleteAcls(List.of(
                            permit(TOPIC, AclOperation.READ).toFilter()
                        )).all().get();
                        case "extend" -> admin.createPartitions(Map.of(LIVE,NewPartitions.increaseTo(3))).all().get();
                        case "trim" -> admin.deleteRecords(Map.of(FIRST,RecordsToDelete.beforeOffset(2))).all().get();
                        case "replace" -> {
                            admin.deleteTopics(List.of(CRASH)).all().get();
                            admin.createTopics(List.of(new NewTopic(CRASH,4,(short)1))).all().get();
                            // Wait for the new leaders. The metadata published by the
                            // controller may still reflect the deletion on this broker.
                            try (var fresh = producer(false, "none")) {
                                for (int id = 0; id < 4; id++) {
                                    var msg = new ProducerRecord<byte[],byte[]>(CRASH, id, null, values[0]);
                                    if (fresh.send(msg).get().offset() != 0)
                                        throw new AssertionError("Expected new topic storage");
                                }
                            }
                        }
                        case "verify" -> {
                            var offsets=admin.listConsumerGroupOffsets(GROUP).partitionsToOffsetAndMetadata().get();
                            if(offsets.size()!=1 || offsets.get(FIRST).offset()!=2) throw new AssertionError("Group changed");
                            for(var group:admin.listGroups().all().get()) {
                                if(!group.groupId().equals(GROUP)) throw new AssertionError("Unexpected group");
                            }
                            if(admin.listTopics().names().get().contains("silver.missing")) throw new AssertionError("Topic created");
                        }
                        case "quit" -> { say("quit"); return; }
                        default -> throw new IllegalArgumentException("Unknown test command");
                    }
                    say(command);
                }
            }
        }
    }
}
